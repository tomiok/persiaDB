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
