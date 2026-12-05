# Raw data of `docs/perf/2026-12-05-cold-open.md` (ROADMAP 15.2.12)

Copied from the session's scratch directory (`/tmp/persia-wave8/t12`). Everything here is text. Left out:
- the `perf.data` records (8 MB each), which `perf/*.split.txt`, `*.self.txt` and `*.children.txt` summarize;
- the folded stacks;
- the criterion baselines (`target/criterion/*/t12-before`).

The index is a copy of `benches/compare`'s `profile-persia-t33-after/bench.persia` (84 250 720 bytes, SHA-256
`b7f398a2d90e3c00b704f99a4850eeed51023d373aab2242718e54d7b6696f51`). Every run checked its size and SHA-256 before
and after.

| file | backs | content |
|---|---|---|
| `machine-state.log` | §1 | governor, `perf_event_paranoid`, `kptr_restrict`, load and temperatures, read back (never changed) before and after every run, with the time of each read |
| `binaries-cold-open.sha256` | §1 | SHA-256 of the three driver builds: `cold_open-head` (`548f132`, clean, plus the untracked example), `cold_open-instr` (the same plus `scripts/instr.diff` and `scripts/steptime.rs.txt`), `cold_open-fp-head` (the head with `-C force-frame-pointers=yes`) |
| `build/build-*.{log,head,status}` | §1 | the builds' logs, the commit each built, and its `git status` (the example untracked; the instrumented tree's changed files) |
| `build/bench-build*.log` | §5 | the bench builds (the second and third after resizing the fixture) |
| `runs/t1.jsonl` | §2, §3, §6 | run `t1`: one line per open. Fields: `side` (head, instr, dd), `mode` (rw, ro), `temp` (cold, warm), `resident_before` / `resident_after` (`mincore` pages of 20 570), and the driver's JSON in `r`: `open_ms`, `first_query_ms`, `hits`, and for instr `steps` as `[name, ms, calls]` |
| `runs/table-{rw,ro}-{cold,warm}.json` | §2, §8 | `scripts/table.jq` over `t1.jsonl`: the disjoint steps' medians, their sum, and the head binary's median open |
| `runs/step-medians.txt` | §3 | `scripts/steps.jq` over `t1.jsonl`: every span's median per mode and temperature |
| `runs/seg{0,1}.inspect.txt`, `runs/schema.json` | §3.2, §7 | `persia inspect segment --schema schema.json` of the first and second segment frames' payloads (cut out with `dd`) |
| `perf/cold-{rw,ro}-r{1,2}.split.txt` | §3.3 | `scripts/split.awk` over the folded stacks of each record: cycles per bucket |
| `perf/cold-*-r*.{self,children}.txt` | §3.2 | `perf report` heads, self and children |
| `perf/cold-*-r*.{resident,jsonl,record.err}`, `perf/loop-*.sh` | §1 | each record's 10 residency reads before its opens (all `0/20570`), the driver's output, `perf record`'s stderr, and the loop it ran |
| `bench/database-t12-before.log`, `bench/read_only-t12-before.log`, `bench/search_suite-t12-before.log` | §5 | criterion, baseline `t12-before` |
| `bench/database-t12-before-{229,111}mb-discarded.log` | §5 | the two earlier fixture sizes, discarded |
| `scripts/` | §1 | `build.sh`, `run-cold.sh`, `rec.sh`, `machine-state.sh`, `split.awk`, `steps.jq`, `table.jq`; the driver (`cold_open.head.rs.txt`, `cold_open.instr.rs.txt`); the eviction and residency tool `pcache.rs.txt` (`posix_fadvise(DONTNEED)`, `mincore`); the scratch instrumentation (`instr.diff`, `steptime.rs.txt`) |

Rust sources are stored as `.rs.txt`, so no repository tool treats them as code.

Two slips in the session, kept visible:
- The fixture was sized by trial: 229 MB, then 111 MB, then 76.7 MB, the size kept.
- The fifth cold `dd` read (286.3 ms) is an outlier left in `t1.jsonl`. The finding gives the median of the five.

## 15.2.13 (the finding's §9)

| file | backs | content |
|---|---|---|
| `runs/t2.jsonl` | §9.1 | run `t2`: the base, after and after-instr binaries, cold and warm, read-write and read-only, with the first query |
| `runs/step-medians-t2.txt` | §9.1, §9.2 | every span's median of the after-instr binary (`9087ed3` + `scripts/instr-after.diff`), the first-use check included ("Q1") |
| `binaries-cold-open-after.sha256` | §9.1 | the after (`5785790`) and after-instr (`9087ed3`) drivers |
| `bench/*-t13-after.log`, `bench/segment_open-t13-base.log` | §9.3 | criterion, baselines `t13-after` (head) and `t13-base` (the base's `segment_open`, its own worktree and target dir) |
| `ab/tables.txt`, `ab/*.log`, `ab/binaries*.sha256` | §9.4 | the `search_suite` A/B (`ab1`, `ab2`) and the aligned A/B, medians per run |
| `ab/perf/*.self.txt`, `ab/nm-hot.txt` | §9.4 | the records of `or` and `explain_filtered` on both aligned binaries, and the hot functions' addresses |
| `compare/` | compare write-up | the four runs' reports, ids, SHA-256, binaries, `git status` before and after, the driver's output |
| `mut/` | §9.5 | the eight mutants and what each failed |
| `fuzz-segment.log`, `fuzz-database_open.log` | §9.5 | 180 s of each target on `9087ed3` |
| `pruning-base.log` | ROADMAP 15.2.46 | the unseeded `pruning.rs` proptest case failing on the base `548f132` too |
| `bench/estimates/<group>/<bench>/<baseline>.json`, `ab/estimates/<ab>/<row>/<run>.json` | §5, §9.3, §9.4 | criterion's `estimates.json` of every bench row the finding quotes: the numbers are their medians (the logs print criterion's other estimate) |
| `perf/fst-leaves.txt` | §3.2 | the FST value walk's and `fst_check`'s cycles by leaf frame, from the folded stacks of `perf/cold-rw-r{1,2}` |
| `compare/compare-*run-*.log`, `compare/build-*.log` | compare write-up | each run's driver log (the discarded set of head run 1 is in `compare-run-1.log`) and the builds |

In `runs/t1.jsonl` and `runs/t2.jsonl`, `side: "head"` is the base `548f132` (the session's first build), and `after` is
`5785790`. `machine-state.log` holds every read of the session, 12:39:05 to 17:23:12.
