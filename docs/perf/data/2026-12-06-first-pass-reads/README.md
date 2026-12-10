# Data: ROADMAP 15.2.49, phase 1 (2026-12-06)

Internal, single desktop (the 15.2.8 machine: AMD Ryzen 5 3600, Linux 7.0.0-44-generic, the index on ext4 on a Crucial
BX500 SATA SSD), not publishable (BENCHMARKS.md §1, §12). Scripts are committed as they ran (`.rs` ones as `.rs.txt`);
they name the scratch directory they ran in (`/tmp/persia-wave8/t49`). The finding is
`docs/perf/2026-12-06-first-pass-reads.md`.

- `profiling-state.csv`: governor, `perf_event_paranoid`, `kptr_restrict`, read back (never changed) before and after
  every run and record, each with its time; the note has the 1-minute load. Three `aborted` lines: `t49c`, `t49d` and
  `t49e` were first started with a broken edit of `run49.sh` and stopped before running anything; they ran after it
  was repaired. `rec rw r0` was a trial record to shape `split49.awk`, deleted.
- `build/binaries.sha256`: the drivers and `pcache`, for driver v1 (runs `t49a`–`t49e`) and v2 (`t49f`–`t49h`, the
  perf records). Code: `origin/main` `196c6b1` in every worktree.
- `scripts/`:
  - `first_pass.rs.txt` (v2) and `first_pass-v1.rs.txt`: the driver, an untracked example of `persia`. v2 adds
    `--passes N` and the resident memory after the open, the first query and at the end.
  - `instr49.diff`: the read log (worktree `t49-instr`); `readlog-print.rs.txt`: what the instrumented and prototype
    drivers append to print it.
  - `proto49-v1.diff`, `proto49-v2.diff`: the prototype worktree's diff against `196c6b1` (`t49-proto`; v2 adds
    `pg`, `lists=3`, `log`). `variants.tsv`: each prototype side's `P49` switches:
    `open` (ask for the open's ranges ahead), `kept-pread` (kept ranges and frame headers by `pread` when mapped),
    `terminfo`, `lists` (`=2` with positions, `=3` without freqs), `ids` (§5.1 of the finding), `ra=G` (a miss asks
    for its aligned group of G blocks), `pg=G` (the plan's advice covers aligned groups of G blocks), `span` (a read
    of several blocks, and any read through `read_into`, asks for its blocks first), `log` (the read log, with the
    advice calls).
  - `build49.sh`, `build-proto49.sh`: the builds, one target directory per tree, through the serialized cargo
    wrapper.
  - `run49.sh`: the timed runs (eviction verified by `mincore`, else it stops; index size and SHA-256 checked before
    and after; the profiling state checked, else it stops). `collect49.sh` + `first49.jq`: the open and first query by
    side; `pass49.jq` + `passmed49.sh`: the pass by row; `warm49.sh`: the warm cost; `flat49.sh`, `sections49.jq`,
    `adjacent49.awk`, `wait49.jq`: the read log by section, its runs of neighbours, and the time in reads.
  - `rec49.sh`, `split49.awk`: the perf records and their split. `pcache` is #165's
    (`docs/perf/data/2026-12-05-cold-open/scripts/pcache.rs.txt`).
- `runs/` (`times.txt` has each run's start and end):
  - `t49a` (15 cold iterations, 5 warm; `base-rw base-ro instr-rw instr-ro`): `t49a-table.json`, `t49a-first.jsonl`
    (each run's first line: the open and the first query), `t49a.meta.jsonl` (residency before and after each run).
  - `t49b` (7 cold, 3 warm; the same four sides with the pass): `t49b-pass.tsv` (rows by side: p50, p99, max, summed
    ms, disk requests, KiB, the device's ms reading, queries with I/O, block-cache misses, major faults, and for the
    read log blocks, summed read ms and decode ms); from iteration 1 of the read log: `t49b-sections-{rw,ro}-cold-1.tsv`
    (blocks by row and section), `t49b-wait-{rw,ro}-{cold,warm}-1.tsv` (time in reads, decoding, the rest),
    `t49b-adjacent-rw-cold-1.tsv` (runs of neighbours; requests had each miss read a group of 2 to 32 blocks),
    `t49b-term-00002-rw-cold-1.tsv` (one query's reads in order).
  - `sections-by-segment.tsv`: each segment's sections (bytes, blocks), from `persia inspect segment` on the six
    frames' payloads.
  - `t49c` and `t49h` (15 cold, 5 warm; the open and first query of the prototype's variants; `t49h` on the v2
    binaries, with resident memory): `*-table.json`, `*-first.jsonl`, `*.meta.jsonl`.
  - `t49d`, `t49e`, `t49f` (7 cold, 3 warm; the pass of the variants): `*-pass.tsv`, `*.meta.jsonl`;
    `t49f-term-00016-alllog-rw-cold-1.tsv`: one query's advice calls and reads under `terminfo,lists,ids`.
  - `t49g` (7 warm runs of five passes per side): `t49g-warm.tsv` (`pass0`: page cache warm, block cache empty;
    `warm`: passes 2–5 together).
  - Disk counters are `/sys/block/sda/sda2/stat` around each open and query (other processes' reads count too; none
    ran).
  - Not committed: the runs' per-query files (238 MB, mostly read logs) and the folded stacks.
- `perf/`: `cold-{rw,ro}-r{1,2}`: `.split.txt` (the shares of §3), `.self.txt` (`perf report --no-children`),
  `.first.jsonl` (the open and first query of each recorded run), `.resident` (the `mincore` check before each),
  `.record.err`, `loop-*.sh`. The `.data` files (22–29 MB) and the folded stacks (93–108 MB) are not committed.

## Phase 2 (2026-12-06 and 2026-12-07): the hints as implemented

The same machine, index and scratch directory. Everything of phase 2 is under `phase2/`, except its scripts
(`scripts/`, beside phase 1's) and one phase-1 table added late (`runs/t49b-pagecache-rw-cold-1.tsv`: from `t49b`'s
read log of the base's read-write cold pass, by row and section, the block reads and how many of them returned in
under 30 µs, that is from the page cache; the finding's §9.4). The finding's §9 reads these files; the comparison
runs are written up in `docs/benchmarks/compare-2026-12-07-200k-after-15.2.49.md`.

- `phase2/profiling-state-phase2.csv`: as `profiling-state.csv`, 330 reads from 2026-12-06 22:36 to 2026-12-07 23:36
  and 108 more on 2026-12-08 and 2026-12-09 from 17:48 to 00:07 (the cycles by line, below),
  before and after every run, bench, A/B side and comparison run: governor `performance`, `perf_event_paranoid` 1,
  `kptr_restrict` 1 in every one. `run49.sh` and `rec49.sh` write it since phase 2 (their `CSV=` line; phase 1 wrote
  `profiling-state.csv`).
- `phase2/build/`: `head.head` (the measured commit, `10aa49f0`), `binaries-head.sha256` (the driver at the head and
  at the base), `binaries-after49.sha256` (the criterion benches), `binaries-align.sha256` (the aligned rebuilds).
- `scripts/` added by phase 2:
  - `build-head49.sh`: the driver at the head (worktree `t49-head`, its own target directory) through the serialized
    cargo wrapper. `state49.sh`: one read of the profiling state, appended with its time; it exits non-zero when the
    state is not the expected one.
  - `bench49.sh`: criterion `--save-baseline` before (base) and after (head) on `search_suite`, `read_only`,
    `database` (`open_13_segments`) and `segment` (`segment_open`). `ab49.sh`: A/B of the rows that moved, base and
    head alternating on the same binaries. `ab-align49.sh`: the three rows that read slower at the head
    in that A/B (`reopen_13_segments`, `term`, `sorted`) on rebuilds with `-C llvm-args=-align-all-functions=6`,
    base, head, head, base. `medians.sh`: criterion's medians and their
    intervals from the `estimates.json` files.
  - `compare49.sh`: the four comparison runs (head, base, head, base), each side's binaries built first.
  - `drv-align49.sh`: the driver rebuilt at the base and at the head with every function aligned, in
    `ab-align49.sh`'s target directories, then `t49r`'s warm run again on those binaries (`t49s`).
    `sorted49.sh`: the warm `sorted` row alone, base, head, head, base for 20 rounds per mode, on a pair of
    binaries (`t49t` aligned, `t49u` as measured).
  - `remeasure49.sh`, `compare49b.sh`, `compare49c.sh`, `exp56-cold-miss.diff`: the reverted change's
    measurements (the finding's §9.7).
  - `mut49.sh`: the mutation check (one mutant a line: id, file, the original line, the mutant line, the tests to
    run; it copies the file, replaces the line, runs the tests, reads from the log whether the mutant compiled and
    whether a test failed, restores from the copy and checks the tree against HEAD).
- `phase2/runs/` (`times-phase2.txt` has each run's start and end; sides `base-rw base-ro head-rw head-ro`):
  - `t49p` (15 cold iterations, 5 warm): the open and the first query, `t49p-table.json`, `t49p-first.jsonl`,
    `t49p.meta.jsonl`.
  - `t49q` (7 cold, 3 warm): the cold pass by row, `t49q-pass.tsv`, `t49q.meta.jsonl`.
  - `t49r` (7 warm runs of five passes): `t49r-warm.tsv` (`pass0`: page cache warm, block cache empty; `warm`:
    passes 2–5), `t49r.meta.jsonl`.
  - `t49s` (as `t49r`, on the aligned rebuilds of the driver; sides `abase-*`, `ahead-*`): `t49s-warm.tsv`,
    `t49s.meta.jsonl`; the binaries in `phase2/build/binaries-drv-align.sha256`.
  - `t49t.tsv` (aligned) and `t49u.tsv` (as measured): one line per run of `sorted49.sh`: round, place in the
    round, binary, mode, the p50 of the run's warm `sorted` queries in ms, their summed ms, block-cache misses
    of the warm passes, queries.
  - `t49v-perfstat.tsv`: `perf stat` of the same run (`first_pass <index> [--read-only] --passes 9 --kinds
    sorted`), three rounds of `base`, `head`, `abase`, `ahead`, read-write and read-only: round, binary, mode,
    user-space instructions, cycles, branch misses (02:56:29 to 02:56:42 in the state log).
  - `t49-perf-symbols-sorted.tsv`: cycles by symbol of that run read-write (`perf record -e cycles:u -F 20000`,
    three records per side, 03:09:43 to 03:09:48 in the state log): head minus base, base, head, in 10⁶ cycles, the
    symbols' generic arguments cut. The records themselves are not committed.
  - The reverted change (the finding's §9.7; `scripts/exp56-cold-miss.diff`, commit `167e074e`, reverted by
    `eb469d73`), measured by `scripts/remeasure49.sh` (`remeasure49.out`: each step's start; its last step
    stopped on a freshness check of the unchanged base binaries and was run again by hand):
    `t49w.tsv` (the `sorted` rounds, base against a scratch build of the change, `build/binaries-head7.sha256`),
    `t49x-table.json` and `t49x.meta.jsonl` (`t49p`'s protocol at `167e074e`), `t49y-pass.tsv` (`t49q`'s),
    `t49z-warm.tsv` (`t49r`'s), their `t49y.meta.jsonl` and `t49z.meta.jsonl`, `t49ab.tsv` and `t49ac.tsv` (the
    `sorted` rounds as built and aligned;
    `build/binaries-head2.sha256`), `bench/before-after-after49b.txt` and `bench/binaries-after49b.sha256`
    (criterion before/after), `mut/mutants49-run4.txt` and `mut/results-run4.txt` (the moved line's mutant,
    killed).
- `phase2/sanity/`: **context only**, short runs (3 to 5 iterations) taken while the gate was being reworked, on
  binaries that are not the measured head (`times.txt`; `s<n>-table.json` the open and first query,
  `s<n>-pass.tsv` the cold pass): `s1`–`s3` the first committed gate, `s5` a gate at the
  lookup, `s6` the rule that leaves a block to the kernel when the block before it is cached (the finding's §9.4,
  ROADMAP 15.2.53). No number of the finding's result tables comes from here. `s5-log-rw-summary.tsv`: one cold
  read-write pass of the `s5` build with the read log (taken again on 2026-12-07 02:47, the first log was not kept):
  by row and section, the hints, how many of them the same query then read, the block reads, and how many of those
  the same query had asked for.
- `phase2/bench/`: `after49-<bench>-{base,head}.log` (criterion's output), `estimates/` (each row's `before` and
  `after` `estimates.json`), `before-after.txt` (the medians with their intervals), `ab1-search-table.txt` and
  `ab1-read_only-table.txt` (A/B: base, head, base, head), `align-table.txt` (aligned rebuilds: base, head, head,
  base, µs).
- `phase2/compare/`: `compare49.out` (the four runs' output with their times), `compare-run-{1,2}.id` and
  `compare-base-run-{1,2}.id` (the run ids), `report-run{1,2}.md` and `report-base-run{1,2}.md` (`compare report`
  of each), `results.sha256` (the results files, which stay not committed: they stay in the `perf-batch1` worktree),
  `binaries-compare.sha256` and `binaries-compare-base.sha256`.
- `phase2/compare-167e074/`: the comparison runs at the reverted change (`scripts/compare49b.sh`, then
  `compare49c.sh` after the machine's suspend; `compare49b.out`, `compare49c.out`): `report-run1.md` and
  `report-run3.md` (head), `report-base-run{1,2,3}.md`, the `.id` files (`compare-run-2.id` is empty: that run
  stopped, disturbed, and left no result), `results.sha256`, the binaries' SHA-256. `report-base-run1.md` is
  the run the suspend fell into (03:50:42 to 10:04:59).
- `phase2/mut/`: `mutants49-v1.txt` (run 1's list, 28 mutants of the code at `080f89b1`) and `results-run1.txt` (28
  killed, each with the tests that failed); `mutants49-run2.txt` and `results-run2.txt` (13 mutants of the code the
  review fix-up changed, at `f8a60c81`: 12 killed, `g6` survived); `mutants49-run3.txt` and `results-run3.txt` (`g6`
  again at `10aa49f0`, which added its test: killed). `mutants49.txt` is the list as it stands at `f8a60c81`: the 35
  ids of both runs, those of run 2 with their lines of the reworked gate.
- `phase2/fuzz/segment.log`: the `segment` target, 180 s at `f8a60c81` (4 589 runs in 181 s, no crash).
- `phase2/review/verdicts.tsv`: the review's 21 findings after their verification (severity, confirmed or not, the
  finding in one line; the four `major` lines are three findings, two reviewers found the gate's). Fixed in
  `f8a60c81`, or a ROADMAP leaf (15.2.54, 0.6.14), or named as not covered by a test in the finding's §9.5.

## After #169: the count out of the block cache (ROADMAP 15.2.56, 2026-12-07)

The finding's §9.8. Commit `00785fa5` (and its test `9421cfd2`), measured against the base `196c6b1` on a machine
in use; the files are beside phase 2's.

- `scripts/chain57.sh` (the mutation check, then `remeasure57.sh`, then `compare57.sh`; `phase2/runs/chain57.out`
  has each step's start), `scripts/remeasure57.sh` (the driver rebuilt as built and aligned,
  `phase2/build/binaries-head3.sha256`; the runs below; criterion), `scripts/compare57.sh` (two head and two base
  comparison runs, alternating), `scripts/compare57n.sh` (the same-session A/B with `--allow-noisy`, persia only:
  not eligible), `scripts/harness-tonight.sh` (the eligible runs, two per side, each started when the desktop
  session is idle and held under a sleep inhibitor; not run yet when this was written).
- `phase2/runs/`: `t57p-table.json`, `t57p.meta.jsonl` (`t49p`'s protocol), `t57q-pass.tsv`, `t57q.meta.jsonl`
  (`t49q`'s), `t57r-warm.tsv`, `t57r.meta.jsonl` (`t49r`'s), `t57s.tsv` and `t57t.tsv` (the `sorted` rounds as built
  and aligned, as `t49u` and `t49t`); their times are in `times-phase2.txt`.
- `phase2/bench/before-after-after57.txt`, `binaries-after57.sha256`: criterion, one before/after.
- `phase2/compare-00785fa/`: `report-run1.md` and `report-run2.md` (the two eligible head runs, `compare-run-1.id`
  and `compare-run-2.id`), `base-runs-stopped.txt` (why the base run after each of them left no result),
  `report-noisy-{base,head}-{1,2}.md` and `compare57n.out` (the A/B that is not eligible), `results.sha256` (the
  result files, not committed: they stay in the `perf-batch1` worktree), the binaries' SHA-256.
- `phase2/mut/`: `mutants49-run5.txt` and `results-run5.txt` (five mutants of the moved count at `00785fa5`: three
  killed, `h4` survived, `h5` did not apply, its line was written wrong), `mutants49-run6.txt` and
  `results-run6.txt` (the five again at `9421cfd2`, `h5`'s line corrected: all killed).

## The clean set at `6eafc17` and the adapter's profile (2026-12-07, 15:23 to 16:25)

The finding's §9.9. One idle session under one sleep inhibitor; three sides: `old` (`196c6b1`, before #169), `main`
(`19ed142`), `head` (`6eafc17`).

- `scripts/build-final57.sh` (every binary of the three sides, built first; `phase2/final-6eafc17/SHA256SUMS`,
  `build-final57.out`), `scripts/final57.sh` (the session: the harness, the driver, criterion;
  `phase2/final-6eafc17/final57.out` has each run's start, end, exit status and discarded sets),
  `scripts/prof57.sh` (the adapter's profile).
- `phase2/final-6eafc17/`: `report-{old,main,head}-{1,2}.md` (`compare report` of the six runs, all eligible),
  `results.sha256` (their result files, not committed: they stay in the `perf-batch1` worktree), `reopen-table.txt` (criterion's
  `read_only/reopen_13_segments` medians: as built old, main, head twice; aligned old, head, head, old).
- `phase2/runs/`: `t58p-table.json`, `t58p.meta.jsonl` (`t49p`'s protocol, old against head), `t58q-pass.tsv`,
  `t58q.meta.jsonl` (`t49q`'s), `t58s.tsv` and `t58t.tsv` (the `sorted` rounds as built and aligned).
- `phase2/final-6eafc17/prof/`: `perfstat.tsv` (side, round, user-space instructions, cycles, branch misses, the
  `sorted` p50 the adapter printed under `perf stat` and under `perf record`, in ms: context), `symbols.tsv` (cycles
  by symbol, mean of three records per side: head minus old, main minus old, old, main, head, in 10⁶ cycles, the
  symbols' generic arguments cut), `prof57.out`. The records themselves are not committed.
- The idle-triggered service of `scripts/harness-tonight.sh` was stopped before its first run finished, when the
  machine was handed over for this session; its partial result is not used.

## The hit inlined always, the miss a cold function (2026-12-07, 18:02 to 23:36)

The finding's §9.10. Commit `8e2c9954` (tests `afd3eba0`, `a3f5319e`). Three sides: `old` (`196c6b1`, before #169),
`main` (`7c24d48`), `head` (`afd3eba`). Five timed sessions, each under a sleep inhibitor (`systemd-inhibit
--what=idle:sleep`; the first as one command that runs `final58.sh`, then `prof58.sh`): 18:02 to 19:24, 22:15 to
22:27, 22:27 to 22:54, 23:12 to 23:19, 23:34 to 23:36. Between the first and the second the machine was suspended
(19:30 to 22:14, during a build that was not under an inhibitor; nothing was being timed;
`phase2/final-afd3eba/suspend-journal.txt` has the journal's two lines).

- `scripts/build-final58.sh`, `build-final58b.sh`: the binaries, before anything is timed
  (`phase2/final-afd3eba/SHA256SUMS`, `build-final58.out`, `build-final58b.out`). Old's binaries are §9.9's and
  phase 2's (as built, its aligned driver, its benches), copied and checked by SHA-256; its aligned adapter is
  built here. The as-built adapters are built with the whole compare workspace, the aligned ones for the
  adapter's package alone. Main and head
  are built here: the CLI, the compare workspace, the driver, criterion's `read_only` and `search` benches; with
  every function aligned, the adapter and the driver of each, and the two benches of the head (main has no aligned
  bench).
- `scripts/final58.sh` (the first session: the harness, the driver, criterion; `final58.out` has each run's start,
  end, exit status and discarded sets), `scripts/prof58.sh` (the adapter's profile, as built and aligned, then two
  variants).
- `scripts/symbols58.sh`, `collect58.sh`, `sortedmed58.sh`: the tables below from the session's output (`nm` on
  the binaries; `compare report`; a `sorted49.sh` set by mode: each side's median, the median of the rounds'
  differences, the rounds with the second side slower).
- `phase2/final-afd3eba/`:
  - `report-{old,main,head}-{1,2}.md` (`compare report` of the six runs, all eligible), `results.sha256` (their
    result files, not committed: they stay in the `perf-batch1` worktree).
  - `reopen-table.txt` (criterion's `read_only/reopen_13_segments` medians: as built old, main, head twice; aligned
    old, head, head, old), `search-table.txt` (`search_suite`, the first session's runs: as built old, main, head
    twice; aligned old, head, head, old), `search-table-all.txt` (those and `x58b.sh`'s: by row and side, the
    number of runs, the median of their medians, each run's median in the order taken), `search-table-means.txt`
    (the same runs read again by `scripts/searchmean58.sh`, no new run: by row and side, the mean of the runs'
    medians and each run's median to three decimals, the head's mean over old's in per cent; over all the runs,
    then over the first session's alone. The finding's differences are these means; the script was corrected after
    the file was written, see its header, and still writes it byte for byte).
  - `sorted-table.tsv` (`t59s` to `t59v`), `sorted-table-x58a.tsv` (`t59w` to `t60a`): label, the two binaries,
    mode, rounds, each side's median p50 in ms, the median of the rounds' differences, rounds with the second
    binary slower.
  - `symbols-nm.txt` (side, binary, symbol, how many instances are defined), `symbols-nm-vB.txt` (the same for
    variant B's four binaries).
  - `prof/`: `perfstat.tsv` (tag, round, user-space instructions, cycles, branch misses, the `sorted` p50 the
    adapter printed under `perf stat` and under `perf record`, in ms: context; tags `old`, `main`, `head`, then
    `a<side>` aligned, then `xold`, `xhead`, `xvB`, `xvC`), `symbols.tsv`, `symbols-aligned.tsv` (cycles by symbol,
    the mean of three records a side: head minus old, old, main, head, in 10⁶ cycles, the symbols whole, those
    under 10⁶ on every side left out), `symbols-variants.tsv` (vC minus old, old, head, vB, vC),
    `lookup-symbols-in-records.tsv` (tag, record, percent of the record's samples, symbol: the lookup's functions
    in each record), `prof58.out`. `perfstat-x58a.tsv`, `symbols-x58a.tsv` (vB minus old, old, head, vB as
    built), `symbols-x58a-aligned.tsv` (the same aligned), `lookup-symbols-in-records-x58a.tsv`: the second
    session's (tags `yold`, `yhead`, `yvB`, `yaold`, `yahead`, `yavB`). The records themselves are not committed.
  - `segment-table.txt` (criterion's `segment_record_reads`: row, side, the three runs' medians in µs per 1 000
    reads), `SHA256SUMS-c` and `build-final58c.out` (the `segment` bench at old and at the head, as built).
  - `engine-suite.txt`: the result line of every test binary of `cargo test -p persia-engine --features
    test-hooks` at `a3f5319e`.
- `phase2/runs/` (times in `times-phase2.txt`): `t59p-table.json`, `t59p.meta.jsonl` (`t49p`'s protocol, old
  against head), `t59q-pass.tsv`, `t59q.meta.jsonl` (`t49q`'s), `t59r-warm.tsv`, `t59r.meta.jsonl` (`t49r`'s, the
  fourth session); the `sorted` rounds: `t59s.tsv` (old, head, as built), `t59t.tsv` (aligned), `t59u.tsv` (main,
  head, as built), `t59v.tsv` (aligned), `t59y.tsv` (old, head, aligned, the second set), `t59w.tsv` (old, vB, as
  built), `t59x.tsv` (aligned), `t59z.tsv` (head, vB, as built), `t60a.tsv` (aligned).
- The variants (context): `scripts/exp58-B-touch-inlined.diff` (vB) and `exp58-C-get-inlined-into-touch.diff`
  (vC), each on top of the head; `scripts/build-vB58.sh` (vB's four binaries, the diff applied and taken back;
  built as the head's but for the as-built adapter, which is built for its package alone; `build-vB58.out`, `SHA256SUMS-vB`; its as-built adapter has the bytes of the one
  `prof58.sh` profiled), `scripts/x58a.sh` (the second session; `x58a.out`), `scripts/collect58x.sh`. vC's adapter
  was built once, as built, before the first session (its SHA-256 is in `prof58.sh`).
- `scripts/x58b.sh` (the third session: criterion's `search_suite`, four more runs a side as built and four
  aligned; `x58b.out`, whose table lines end with a space that `search-table-all.txt` no longer has). Changed after
  the run, in the review of #172: its header said "up to 20 %", which is `and`'s (`or` reaches 29 %), and its table
  printed that trailing space. Corrected again from that review's last round, after #172 was merged (the run was
  not made again; the script's header says what changed): the table needs every one of the 26 baselines of each
  of the nine rows and stops without writing when one is missing, where it printed a median of fewer runs.
- `scripts/build-final58c.sh`, `x58c.sh` (the fourth session, after the review: the driver's warm pass over every
  row and criterion's `segment_record_reads`; `x58c.out`).
- `scripts/x58d.sh` (the fifth session: the adapter's profile on old, the head and vB all built for the adapter's
  package alone, as built, with the harness's old and head in the same rounds, nine rounds; `x58d.out`,
  `SHA256SUMS-p`; `prof/perfstat-x58d.tsv` as `perfstat.tsv`, tags `wold`, `whead` for the workspace builds and
  `pold`, `phead`, `pvB` for the others; `prof/lookup-symbols-in-records-x58d.tsv`). The head built alone is at
  `a3f5319e`, whose code is `afd3eba`'s but for a comment. `scripts/build-p58.txt`: the commands that built the
  two binaries built alone here and that wrote the two tables, as they were typed. `x58d.sh`'s round arguments
  were corrected after the runs (review of #172): one argument now runs that round, and no round run or a failed
  round, `perf report`'s included, ends with a non-zero status; the two runs made, with no argument and with `4 9`,
  ran the rounds they would run now. Corrected again from that review's last round: a `perf stat` file without a
  count for one of its three events stops the script (the 45 files of the two runs pass that check).
- `phase2/mut/`: `mutants58-run7.txt` and `results-run7.txt` (nine mutants of the hit and the miss at `8e2c9954`:
  seven killed, `m5` and `m8` survived), `mutants58-run8.txt` and `results-run8.txt` (`m5`, `m8` and two more at
  `afd3eba0`: all killed), `mutants58-run9.txt` and `results-run9.txt` (five more at `a3f5319e`: all killed).
  `scripts/mut58.sh` is the script run 9 ran, corrected afterwards from the last review round of #172 (its header
  says what changed; no mutant was run again, and the recorded logs of runs 7 to 9, replayed through a stub of
  cargo, give the three result files again byte for byte): it reads each of its two cargo runs from that run's
  own log and exit status, where it read one log of both. It
  takes the list as its second argument and checks that `cache.rs` is HEAD's; runs 7 and 8 read the list as
  `mutants58.txt` in the scratch directory and checked the whole tree. A result line names at most four of the
  tests that failed. Run 7 ran on the tree of `8e2c9954`
  but for comments reworded before that commit was amended. `m15`'s label in run 9's list is narrower than the
  mutant, which takes the lock once more on every miss of a keeping cache.

## Cycles by line in the aligned builds (ROADMAP 15.2.56, its first step; 2026-12-08 17:38 to 2026-12-09 00:18)

The finding's §9.11. Measurement only: no engine code changed. Two sides: `old` (`196c6b1`, before #169) and
`head` (`4f00e71`, `main` after #172); and, as a control in the third to fifth sessions and in step E's `sess61g.sh`
(there the first side), `main` before #172 (`7c24d48`). Everything is under `phase2/lines-4f00e71/` but the scripts
(`scripts/`, the ones named `*61*`), the driver's two sets of rounds (`phase2/runs/t61t.tsv`, `t61u.tsv`, their
times in `times-phase2.txt`) and the profiling state
(`phase2/profiling-state-phase2.csv`: 108 reads on 2026-12-08 and 2026-12-09, all `performance`, 1, 1; the eight
whose note says `smoke`, `smokex` or `(af)` belong to trial runs of the scripts, 17:48 to 18:01, whose output was
deleted).

- The binaries (not committed; each is checked against these sums before a session, and all were checked against them
  again after the last one: `sums-check-after-step-e.txt`, 00:17:52):
  - `scripts/build61.sh` (`build61.out`, `SHA256SUMS`; run once): each side's adapter and driver with every function the
    build compiles aligned (`adapter-persia-aligned`, `first_pass-aligned`: old's are §9.10's files, the head's are
    built at `4f00e71` and have the `.text` section of §9.10's head binaries) and the same with frame pointers
    (`adapter-persia-afp`, `first_pass-afp`; the driver's with line tables).
  - `scripts/shuf61.sh` (`shuf61-12.out`, `shuf61-48.out`, `shuf61-48-finish.out`, `SHA256SUMS-shuf`): the aligned
    adapter of each side linked again with the linker's section shuffle, seeds 1 to 48 (`shuf/functions.tsv`: side,
    seed, function, its address; each relink's `top_sorted` and `Postings::advance` are compared with the unshuffled
    ones, the instructions that name a GOT slot or an anonymous constant left out), and the adapter built alone as built
    (`adapter-persia-alone`; old's is §9.10's fifth session's). It ran three times: for 12 relinks before the first
    session (that run printed the 26 checksums themselves); for 48 before the second, where it linked seeds 13 to 48 of
    each side (72 relinks; for seeds 1 to 12 cargo found the first run's outputs up to date and linked nothing, so those
    24 files are the first run's) and stopped at its last step on a check that wanted the head's as-built adapter built
    again ("not rebuilt", a message the script no longer has); and, that check corrected and the stamp the second run
    had made again put back by hand to the first run's time (`touch -d`, 17:52:05), once more to finish. Its header has
    this.
  - `scripts/shuf61m.sh` (`shuf61m.out`, `SHA256SUMS-shuf-main`, `shuf/functions-main.tsv`): the control, the aligned
    adapter of `main` before #172 (§9.10's file) linked again the same way, seeds 1 to 48. `SHA256SUMS-ws`: the adapters
    of old and of `main` as the harness ran them in §9.10 (built with the compare workspace), copied for the fourth
    session.
  - `scripts/shuf61u.sh` (`shuf61u.out`, `SHA256SUMS-shufu`, `shuf/functions-unaligned-old.tsv`,
    `functions-unaligned-main.tsv`): the adapter of old and of `main` before #172 built for its package alone, as built
    (no alignment; `main`'s is built here, old's is the one above), each linked again the same way, seeds 1 to 48. It
    ran twice in one command, `main` then old, which then wrote the sums: `(cd final61/bin && sha256sum
    old/adapter-persia-alone main/adapter-persia-alone shufu/*) > final61/SHA256SUMS-shufu` (98 lines, the last line of
    `shuf61u.out`).
- The sessions, each one command under a sleep inhibitor: `scripts/sess61a.sh` (`sess61a.out`, 18:22:03 to 18:41:20),
  `scripts/sess61b.sh` (`sess61b.out`, 18:51:35 to 18:56:13), `scripts/sess61c.sh` (`sess61c.out`, 19:26:57 to
  19:33:09), `scripts/sess61d.sh` (`sess61d.out`, 19:53:53 to 19:55:08) and `scripts/sess61e.sh` (`sess61e.out`,
  21:15:36 to 21:22:01); after the maintainer's decisions on #173, `scripts/sess61f.sh` and `sess61g.sh` in one
  inhibited command (`sess61fg.out`, 23:42:06 to 00:07:03), step E.
  - `scripts/stat61.sh`: `perf stat` on the four kinds of binary (`aa`, `af`: the adapter aligned, and with frame
    pointers; `da`, `df`: the driver likewise), ten rounds of old, head, head, old, four groups of at most five events a
    run. `runs/s61a.tsv`: round, place in the round, kind, side, group, event, count; `runs/s61a-p50.tsv`: round, place,
    kind, side, group, the `sorted` p50 the adapter printed (context).
  - `scripts/rec61.sh`: the records, three rounds, of `cycles:u` at 20 kHz (and, for the two frame-pointer kinds, with
    `--call-graph fp`), then of the µops the decoder dispatched, a sample every 200 003. The records are not committed
    (119 MiB; 275 MiB with the sample dumps `post61.sh` makes of them).
  - `scripts/statx61.sh` on a list of adapter pairs (`shuf/list-s61x.txt`, `list-s61y.txt`, `list-s61z.txt`,
    `list-s61w.txt`, `list-s61v.txt`): `runs/s61x.tsv` (the unshuffled pair `s0`, relinks `s1` to `s12` and the as-built
    pair `alone`, four rounds), `runs/s61y.tsv` (relinks `s13` to `s48`, two rounds, the second session, taken after the
    first twelve were seen), `runs/s61z.tsv` (the third session: old's 48 relinks again and `main`'s 48, two rounds) and
    `runs/s61w.tsv` (the fourth: old against `main` on the adapters the harness ran, tag `ws`, and on the unshuffled
    aligned adapters, tag `s0`, ten rounds) and `runs/s61v.tsv` (the fifth: old against `main` on the adapters built
    alone as built, tag `alone`, on their 48 relinks each, tags `s1` to `s48`, and on the harness's, tag `ws`, two
    rounds); round, place, tag, side, group, event, count; `-p50.tsv` as above.
  - `scripts/sorted49.sh` on the two pairs of aligned drivers: `t61t` (`abase`, `ahead6`: aligned) and `t61u` (`fbase6`,
    `fhead6`: aligned with frame pointers). The three drivers copied for it were compared with the session's binaries
    afterwards (the same bytes).
- Step E (the finding's §9.11, item 7): `scripts/build61h.sh` (`build61h.out`, `SHA256SUMS-ws-head`,
  `SHA256SUMS-shufu-head`, `shuf/functions-unaligned-head.tsv`) built the head's adapter as the harness runs it (the
  compare workspace built whole, in a target directory of its own) and the head's adapter built alone, relinked 48 times
  (`shuf61u.sh head 48`). `runs/s61u.tsv` (`sess61f.sh`, list `shuf/list-s61u.txt`: old against the head on the builds
  alone, the harness's and the 48 unaligned relinks of each, two rounds; with its `-p50.tsv`); `runs/s61t.tsv`,
  `s61s.tsv`, `s61r.tsv` and their `-p50.tsv` (`sess61g.sh`, lists `list-s61t.txt`, `list-s61s.txt`, `list-s61r.txt`:
  `main` before #172 against the head, the first side `main`, on the harness's, the unshuffled aligned and the alone
  builds for ten rounds, then on the 48 aligned and the 48 unaligned relinks of each for two). Tables:
  `layouts-e-b-table.tsv`, `layouts-e-b-summary.txt` (s61u), `layouts-e-a-aligned-*` (s61s), `layouts-e-a-unaligned-*`
  (s61r), `stat-e-events.tsv`, `stat-e-rounds.tsv`, `stat-e-kinds.tsv` (s61t; a round there has one run a side), as the
  tables below with `SIDE1=main SIDE2=head` where the first side is `main`.
- After the review of #173 (cubic, vortex-v2), the scripts' checks were tightened (each header says what, after
  "Corrected after its runs, from the review of #173"): the suspend checks of `sess61a.sh` to `sess61e.sh` stop when
  `journalctl` fails, and `sess61d.sh` compares the s0 adapters with §9.10's again after its run; the copies in
  `build61.sh`, `shuf61.sh` and `sess61a.sh` are compared with their sources; the sums writes are checked; `rec61.sh`
  validates its kinds and states two limitations of the records as run (old's record is always taken before head's; the
  profiling state is read around each run, not each record); `dis61.pl`, `same61.pl` and `post61.pl` call `nm`,
  `objdump`, `addr2line` and `dis61.pl` without a shell, `post61.pl` the `dis61.pl` next to it, and its `-line.tsv`
  names every distinct old label of a line; `layouts61.sh` rejects an unknown mode and, like `statsum61.sh`, stops when
  a side has no rows (both, and `statx61.sh`, refuse two sides of one name); `repeat61.sh` needs three relinks for each
  row; `statx61.sh` stops on a missing p50 and takes a first-side name (sixth argument); `layouts61.sh` and
  `statsum61.sh` take `SIDE1`; `mut58.sh` checks `sed`'s status and a failed write of `results.txt`. Every committed
  table these scripts made was made again with them and is the same, byte for byte (the mutation script by its replay of
  runs 7 to 9).
- After the second review of #173 (2026-12-09), more checks (each header says what, after "from the second review
  of #173"): `statsum61.sh` stops when a (kind, group, event) key has rows on one side only, or a kind has no rows on
  a side of an event its mode divides by; `layouts61.sh` stops on a summary with no relinks `s1` to `s99`, or fewer
  than two of a side in a range it summarises, and on a binary with no rows of an event a figure divides by (both
  printed `inf` or `-nan` and exited 0); `repeat61.sh` stops when the tag to leave out is not a relink of the side in
  both tables; `dis61.pl` names the signal that killed a tool (it read "status 0"); `sess61a.sh` to `sess61g.sh`
  remove the journal's temp files on every exit, by a trap; the checks that two files differ in `build61.sh`,
  `build61h.sh`, `shuf61.sh`, `shuf61m.sh` and `shuf61u.sh` stop when a file is missing (`cmp` exits 2, which passed);
  `shuf61u.sh` relinks the head in a target directory of its own (`target-head-p`, seeded once from the compare
  workspace's), where step E (b) relinked in the compare workspace's own directory, put back and checked after;
  `mut58.sh`'s comment on `wf` is finished. Every committed table these scripts make was made again with them and is
  the same, byte for byte: the 22 counter tables (`stat-*`, `layouts-*`), the 54 files of `tables/` (`post61.sh`'s,
  and `same-alone.tsv`, `same-main.tsv` by their command above) and the five `shuf/functions*.tsv`. The corrected
  `shuf61u.sh`, run in a scratch copy with its outputs elsewhere, made the 48 head relinks again byte for byte
  (`SHA256SUMS-shufu-head`) and the same `shuf/functions-unaligned-head.tsv`; `mut58.sh` replays runs 7 to 9 byte for
  byte.
- After vortex-v2's review of #173 (2026-12-09; each header says what): `build61h.sh` makes its stamp only when it is
  missing, as `build61.sh` does (made on every run, a rerun after a stop with nothing left to build read "not built");
  `mut58.sh` turns a `\|` in a mutant's description back into `|` after the split (it stayed `\x01`). Neither was run
  again: `build61h.sh` makes no table, and `mut58.sh`, replayed through a stub of cargo, gives runs 7 to 9's
  `results.txt` again byte for byte (no description in their lists holds a `\|`); a description with one now reads `|`.
- The tables of the counters (`scripts/statsum61.sh`, `scripts/layouts61.sh`, `scripts/repeat61.sh`,
  `scripts/sortedmean61.sh`, `scripts/sortedmed58.sh`; one method: a side's figure is the mean of its runs (over the
  relinks, the mean of the relinks' figures, each the mean of its runs: four for `s1` to `s12` in the first session, two
  elsewhere), a difference is the second side over old):
  - `stat-events.tsv` (kind, group, event, runs old, runs head, old's mean, the head's, head over old in per cent, the
    lowest and highest run of old, of the head), `stat-rounds.tsv` (kind, round, the cycles of group m: old's mean of
    the round's two runs, the head's, per cent; then the rounds with the head above old), `stat-kinds.tsv` (one line a
    kind: cycles old, head, per cent, rounds with the head above, rounds, instructions and branch misses in per cent,
    the decoder's µops old, head, the op cache's old, head, the decoder's share old, head). `stat-main-events.tsv`,
    `stat-main-rounds.tsv`, `stat-main-kinds.tsv`: the same for the fourth session (`runs/s61w.tsv`), the second side
    `main`, by tag where those have a kind (a round there has one run a side, so `stat-main-rounds.tsv`'s figures are
    single runs).
  - `layouts-table.tsv` (tag, side, runs, cycles, instructions, the decoder's µops, the op cache's, the decoder's share
    in per cent, the instruction cache's stalled cycles (`ic_fetch_stall.ic_stall_any`): a binary's figure is the mean
    of its runs) and `layouts-summary.txt` (per side over relinks `s1` to `s48`, then over `s1` to `s12` alone, then
    over `s13` to `s48` alone: mean, standard deviation, lowest, median, highest, of the cycles and of the decoder's
    share; the head's mean over old's with the standard error of the difference; the seeds with the head's relink above
    old's; the correlation of cycles with the decoder's µops and the fitted line; R² of the fit with the stalled cycles
    beside them). `layouts-main-table.tsv`, `layouts-main-summary.txt`: the same for the third session, the second side
    `main`. `layouts-unaligned-table.tsv`, `layouts-unaligned-summary.txt`: the same for the fifth session
    (`runs/s61v.tsv`; the tags `alone` and `ws` in the table, the relinks in the summary). `layouts-old-repeat.txt`:
    old's 48 relinks in the first two sessions against the third (the two means, the relinks' own differences, the
    correlations; then without seed 36).
  - `sorted-means.tsv` (label, the two binaries, mode, runs a side, the mean of each side's runs' p50 in ms, head over
    old, each side's range, rounds with the head slower) and `sorted-table.tsv` (the same sets by the leaf's protocol,
    as `phase2/final-afd3eba/sorted-table.tsv`).
- `tables/`, from the records (`scripts/post61.sh`, `post61.out`; `scripts/samples61.sh`, `scripts/dis61.pl`,
  `scripts/post61.pl`, `scripts/same61.pl`; 10⁶ cycles, or 10⁶ µops the decoder dispatched, the mean of a side's three
  records). After the tables were first made, checks were added to `post61.sh`, `samples61.sh` and `same61.pl` from the
  batch's review (their headers say which) and `post61.pl` was given the `-own.tsv` table; the tables that were there,
  made again, are the same, byte for byte.
  - `symbols-<kind>.tsv`: head minus old, old, head (cycles), the same three for the decoder's µops, the symbol; symbols
    under 10⁶ cycles on both sides left out.
  - `same-<kind>.tsv`: for each symbol of 10 × 10⁶ cycles or more on a side, whether its instructions are the same at
    old and at the head (`same`, `differs`, `only-old`, `only-head`, `neither`: not a symbol of the binary, `several`: a
    name two symbols have), the instructions old, head, the lines of the comparison that differ, the address old, head,
    the size old, head, the symbol. Two more were made by hand with `aa`'s list of symbols (`awk -F'\t' '$2 >= 10 || $3
    >= 10 { print $7 }' tables/symbols-aa.tsv | scripts/same61.pl <old> <other>`): `same-alone.tsv` (the as-built pair)
    and `same-main.tsv` (old's aligned adapter against that of `main` before #172; its `only-head` is `main`'s).
  - `<kind>-ts-*.tsv` (`top_sorted` over a segment view) and `<kind>-adv-*.tsv` (`Postings::advance`): `-loop.tsv` (the
    loop's head, depth, the enclosing loop's head, blocks, instructions, lowest and highest offset, cycles old, head,
    head minus old, decoder old, head, cycles of its own old, head, decoder of its own old, head, the calls made in it),
    `-line.tsv` (cycles old, head, head minus old, decoder old, head, instructions, first offset, the source line with
    its inline chain at the head, old's when it differs, else `=`; lines no sample fell on left out), `-own.tsv` (the
    same summed by the function's own line, the last of the chain: cycles old, head, head minus old, decoder old, head,
    instructions, the line; `da` has no line tables, so one line in each), and for `aa` and `df`, the two kinds where a
    side is slow, `-insn.tsv` (offset, address old, head, cycles old, head, head minus old, decoder old, head, the
    instruction, its source line).
  - `codelines-aa.tsv`, `codelines-df.tsv` (side, the address of a 64-byte line of code, its index among 64, cycles,
    decoder µops, the symbol with most of its cycles; lines of 2 × 10⁶ cycles or 2 × 10⁶ decoder µops or more) and
    `sets-<kind>.tsv` (per index, over every line of the binary's own functions, the samples in the C library and
    outside any symbol being in neither table: old's lines with 0.1 % or more of those cycles, old's cycles, old's
    decoder µops, then the head's three).
  - `callers-af.tsv`, `callers-df.tsv`: from the call-graph records, cycles by a function and its two callers (head
    minus old, old, head, function, caller, the caller's caller) for the lookup's functions and the two the leaf names;
    rows under 0.5 × 10⁶ on both sides left out. A row has 0 on a side when the caller's caller has another name there
    (the closures and folders around `collect`, whose result type changed) or when the function is on one side only
    (hashbrown's `get` and `contains_key` at the head, `RawTable::find` at old).
  - `annotate/<kind>-<side>-<ts|adv>.txt`: `perf annotate --stdio -l` of the side's first record, for `aa` and `df`, as
    perf prints it, the paths of the scratch tree and of the checkouts cut.

## 15.2.53 and 15.2.57, step 1 (2026-12-09): what the cold dense rows lived on

The finding's §9.12. Measurement only: no source change, no ROADMAP change. Code: old `196c6b1`, main `2fcd79d5`
(engine code of `4f00e71`). The same machine and index (`/tmp/persia-wave8/t49/idx/bench.persia`, size and SHA-256
checked before and after every run); scratch directory `/tmp/persia-wave8/t53`. Everything is under
`phase2/hintrule-2fcd79d/` but the scripts.

- `scripts/` added:
  - `build53.sh`: the driver (`first_pass.rs.txt`, unchanged) at main (worktree `t53-main`), and the read log at main
    and at old (`t53-main-i`, `t53-base-i`), each in its own target directory seeded forward; old's plain driver is
    §9.1's. `instr53-main-i.diff`, `instr53-base-i.diff`: the two logging trees against their commits;
    `readlog53.rs.txt` (the engine's log: block reads, kept ranges, hints `hint` and the open's `hraw`, with the page
    cache before and after), `readprobe53.rs.txt` (the `mincore` probe in `persia-storage`, on only when `P53_PROBE`
    names the index), `readlog-print53.rs.txt` (what the logging driver appends).
  - `run53.sh`: `run49.sh` with a side `<binary>+probe` (the probes on) and its own state log; `sess53a.sh`: the one
    timed session (runs `t53a`, `t53b`, `t53c`).
  - `post53.sh`: every table below from the runs. It calls `passmed53.sh` (`passmed49.sh` on this directory, with
    `pass49.jq`), `query53.sh` (each query's latency, requests, sectors), `req53.sh` (requests per query and their sizes),
    `pair53.awk` (queries paired by whether they read at each side), `flat53.sh` and `sort53.sh` (the read logs, one
    line per record; 15.2.49's layout read too), `blocks53.awk` (block reads, fast reads and hints), `join53.awk`
    (main's hints against old's reads), `probe53.awk` (the probes), `proxy53.awk` (the kernel's condition against the
    engine's proxies), `origin53.awk` (which modelled window read a block ahead at old), `sim53.awk` and
    `flipped53.sh` (candidate (a) replayed over main's log), `est53.sh` (the estimate of item 6), `med53.awk` (the
    median over iterations, a run where a count does not occur counting 0).
- `phase2/hintrule-2fcd79d/`:
  - `profiling-state.csv` (8 reads, governor `performance`, `perf_event_paranoid` 1, `kptr_restrict` 1 in each; the
    first pair is the smoke run's), `build/binaries.sha256`, `build/build53.out`, `runs/times.txt`, `runs/sess53a.out`,
    `runs/<run>.meta.jsonl` (residency before and after each run: every cold run 0 of 20 570 pages before). `smoke`: one
    cold pass of three sides to check the logs' format, not used by any table. The runs' own files (23 MB) are not
    committed.
  - `tables/`: `t53a-pass.tsv` (the pass by row, `passmed49.sh`'s columns), `t53a-first.tsv` (side, iterations, open,
    first query, ms), `t53a-queries.tsv` (iteration, side, seq, row, ms, requests, sectors, misses; the rows `term`,
    `and`, `phrase`, `overconstrained/exact`), `t53a-requests.tsv`, `t53a-pairs.tsv` (row, group, queries, old's and
    main's median ms); `t53b-blocks-runs.tsv`, `t53b-blocks.tsv` (by section), `t53b-rows.tsv` (by row),
    `t53b-join-runs.tsv`, `t53b-join.tsv`, `t53b-join-rows.tsv`, `t53b-pass-bytes.tsv`; `t53b-sim-{A,R}-runs.tsv`,
    `t53b-sim-{A,R}.tsv`, `t53b-sim-{A,R}-pass.tsv`, `t53b-flipped-{A,R}.tsv` (row, iteration, flipped queries, those
    that wait for a block read, their waiting reads, covered, queries covered entirely), `flipped-<row>.txt` (the
    flipped queries' seq numbers), `t53b-est.tsv` (the coverage of iteration 1), `t53b-est-iters.tsv` (the same for each
    iteration); `t53c-probe-runs.tsv`, `t53c-probe.tsv`, `t53c-proxy-runs.tsv`, `t53c-proxy.tsv`, `t53c-proxy-rows.tsv`
    (the proxies against the kernel's condition, per run then the median; `AW`: candidate (a)'s whole condition),
    `t53c-origin.tsv` (row, iteration, origin, the row that opened the window, blocks). Each script's header names its
    columns.
