# Finding: the 4–6 % of `search_relaxed/l0`, `l0/compiled` and `l1` after 8.1.16's cache is code placement (ROADMAP 15.2.7)

Status: finding with a profiler, 2026-12-01. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12).
Every number names its bench id, its binary and its run; nothing here is a product claim. Measure and profile only:
no engine code was changed.

The leaf: after 8.1.16's cache (PR #123) `search_relaxed/l0`, `l0/compiled` and `l1` measured 4–6 % slower,
though none of them reaches the cache and no new work is on their path; `docs/benchmarks.md` ("8.1.16 review")
recorded it as a likely placement effect, not a proven cause, and `docs/perf/2026-11-29-term-and.md` §2.3 could not
decide it without `perf`. The two builds that note compared are the branch at `067702e` (8.1.16 as first measured)
and its review fix-up `a842767` (the cache's slots allocated per group, the metrics' `fetch_add`, docs and tests:
`crates/persia-engine/src/query/compile/synonyms.rs`, `db/relaxed/stats.rs`, two doc lines in `db.rs`; nothing in
the postings, matchers or scorers). This finding rebuilds both, measures them beside today's head, and answers with
instruction counts, a self-time profile and the machine code of the hot functions.

## 1. Method and the command lines

Machine: AMD Ryzen 5 3600 (6 cores, 12 threads), governor `performance` on every CPU, `kernel.perf_event_paranoid`
1, `kptr_restrict` 1 (the profiling state, read back, not changed), rustc 1.99.0 (the pin of all four commits),
Linux 7.0.0-31, perf 7.0.14. Load under 1.0 at the start (0.82); no other cargo or adapter process; every build
through the session's serialized wrapper (`CARGO_BUILD_JOBS=2`, a `systemd-run` scope capped at 16 GiB), every
measurement after the builds, one process at a time.

Four binaries of `crates/persia-engine/benches/search.rs` (`cargo bench -p persia-engine --bench search --no-run`,
the `bench` profile, no frame pointers, symbols kept):

| label | source | build |
|---|---|---|
| `head` | `5d9b56c` (`origin/main`, this branch's base) | the repository's target directory |
| `align` | `5d9b56c`, the same source | `RUSTFLAGS="-C llvm-args=-align-all-functions=6"` (every function at a 64-byte boundary), its own target directory |
| `067702e` | the branch of PR #123 at 8.1.16 as first measured | a detached worktree, its own target directory |
| `a842767` | the review fix-up the note measured against | the same worktree and target directory (the dependencies shared) |
| `a842767-align` | `a842767`, the same source | `RUSTFLAGS="-C llvm-args=-align-all-functions=6"`, its own target directory: built as the direct test of §3.1 |
| `a842767-align5` | `a842767`, the same source | `RUSTFLAGS="-C llvm-args=-align-all-functions=5"` (every function at a 32-byte boundary), its own target directory: the second layout sample of §3.2 |

The benches: `search_relaxed/{plain,l0,off,l0/compiled,l1}`, as the leaf names them, on the 4-segment collection
of 50 000 synthetic documents, `w3 w40` (`l0`, `off`, `l0/compiled`, `plain`) and `w3 nosuch` with synonyms (`l1`),
`Threads::Current`. `plain` is `SearchPlan::with_terms` then `search_with`: no cascade, no compiler, so nothing the
fix-up touched is on its path at all; `l0` and `off` run `search_relaxed` with the collection's levels and with
relaxation disabled; `l0/compiled` compiles the text each iteration without synonyms.

1. **Criterion, twice per binary** (`--save-baseline <label>-r<n>`, the five benches by regex; means, µs):
   `<binary> --bench --save-baseline head-r1 '^search_relaxed/(plain|l0|off|l0/compiled|l1)$'`.
2. **`perf stat` per bench, instructions and cycles per iteration.** Criterion's `--profile-time` runs a bench for a
   fixed time without analysis, so each bench ran for 1 s and for 21 s under
   `perf stat -x, -e task-clock,instructions:u,cycles:u,branches:u,branch-misses:u,L1-icache-load-misses:u -- <binary> --bench --exact --profile-time <T> <bench>`,
   twice. The difference of the two counts is 20 s of iterations (the fixture's setup and criterion's warm-up cancel);
   the iteration count is the task-clock difference over the criterion mean of the same repetition's run. **IPC**
   (`Δinstructions / Δcycles`) needs no iteration count and is exact; the per-iteration columns carry the 1–3 % the
   derived count adds (criterion's mean is from another process of the same binary). A second pass (§3.1) ran
   `plain`, `l0` and `l1` on `067702e`, `a842767` and `a842767-align` with the data-side and front-end counters
   instead: `L1-dcache-load-misses:u,dTLB-load-misses:u,stalled-cycles-frontend:u,ic_fetch_stall.ic_stall_any:u`
   beside `task-clock,instructions:u,cycles:u` (`stalled-cycles-backend` is not supported on this CPU), read as
   ratios of the deltas, which need no iteration count. A third pass (§3.2) ran the same without
   `ic_fetch_stall.ic_stall_any` (six events, so nothing is multiplexed) on `a842767-align` and `a842767-align5`
   for all five benches and on `067702e` and `a842767` for `off` and `l0/compiled`, which §3.1 had not run.
3. **Self time by symbol:** `perf record -e cycles:u -F 4000 -D 4000 -o <file> -- <binary> --bench --exact --profile-time 10 <bench>`
   (the delay skips the setup and the warm-up), then `perf report --no-children --sort sym -g none --stdio`.
   User-space symbols come from the bench binary (not stripped; Rust names demangled by perf); no call graph (the
   `bench` profile has no frame pointers, and self time is what the question needs); `cycles:u`, so no kernel
   samples. 45 000–69 000 samples per profile. `perf`'s own cost is the same on every binary: every event ran at
   100 % enabled time (six hardware events, no multiplexing), and the record's 4 kHz is the same load on each.
4. **The machine code:** `nm -S --demangle` for the address and size of each hot function in `067702e`,
   `a842767` and the two aligned rebuilds of `a842767`, `objdump -d --start-address --stop-address` of its body,
   and `diff` of the bodies with only the call and jump targets and the `<symbol>` comments masked: immediates
   and memory displacements are compared as they are (a struct field whose offset changed would show).

Raw outputs: `docs/perf/data/2026-12-01-relaxed-l0-layout/` (its `README.md` names each file: the `perf stat`
outputs of the three passes as CSV, criterion's means of every saved baseline, the `perf report` lists of §4, the
`nm` table and the masked `objdump` bodies of §5, and the binaries' SHA-256). Left out of it: the `perf record`
data files (82 MB; the committed lists are their `perf report`), the bench binaries and criterion's sample files;
the scratch directory `/tmp/persia-wave8/a1/l7/` on the 15.2.8 machine holds them. The binaries (SHA-256,
`binaries.sha256` there): `067702e`
`3c33e14ddc13bca8570c095b129cb6761d2c3d6a16534f74ca372fd1bac33548`, `a842767`
`ad8c95945151ce3e0b2052f671c9fefef8e6fa32c506fd750281b354c0d12b59`, `a842767-align`
`7560a6a889b859312bcc91944dd4f97f2ba97e022c356a94d14a1ad6b7f2f67c`, `a842767-align5`
`1fb061fa27f4cc969a5bbf8ebd992d01406d8afe5dc0cf76b354ca24b988e809`, `head`
`4cdb8fb95166d211d68863586a842e470693fe56084c5b084b1bc0fa1a0bb205`, `align`
`c036366674573b4b1f6bc6d25f81b013107ecb5a25b5e30c18f5af8d76b899aa`.

## 2. Criterion: the pair reproduces, and head has no residual (µs, run 1 / run 2; criterion's 95 % interval ±0.3–2.1 µs on the `w3 w40` benches, up to ±4.7 on `l1`)

| bench | `067702e` | `a842767` | change (means) | the note's numbers (PR #123) | `head` | `align` |
|---|---|---|---|---|---|---|
| `plain` | 448.0 / 453.0 | 466.7 / 475.5 | **+4.6 %** | not measured there | 441.8 / 439.9 | 434.0 / 431.8 |
| `l0` | 450.3 / 452.2 | 475.1 / 478.4 | **+5.6 %** | 453 → 478 (+5.5 %) | 441.8 / 434.4 | 433.9 / 433.8 |
| `off` | 451.4 / 454.2 | 471.3 / 477.9 | **+4.8 %** | not in the table | 442.3 / 435.1 | 420.6 / 435.0 |
| `l0/compiled` | 453.6 / 455.8 | 470.3 / 479.4 | **+4.4 %** | 453 → 480 (+6.0 %) | 443.3 / 442.1 | 435.1 / 432.0 |
| `l1` | 883.5 / 908.4 | 932.0 / 932.6 | **+4.1 %** | 890 → 931 (+4.6 %) | 846.5 / 853.7 | 844.3 / 850.1 |

Three readings:

- **The note's observation is real and reproduces** a week later, from the same two commits rebuilt: +4–6 % on
  every one of the three benches, the same sizes as recorded.
- **`plain` moved the same +4.6 %.** `plain` never enters the cascade or the compiler: its path is the plan and
  the search alone, and the fix-up changed no file on it. Whatever moved the three benches is not work the fix-up
  added to the cascade's path; it is on the search itself, shared by all five.
- **At head there is no residual between `l0` and `plain`:** 0.0 / −5.5 µs (`l0` reads under `plain` in run 2),
  `off` +0.5 / −4.8, `l0/compiled` +1.5 / +2.2 (+0.3–0.5 %, its compile of the text). The 1–2 % gap §2.3 of
  the 15.2.9 finding saw is within the run-to-run spread of the same binary (`l0` 441.8 → 434.4, −1.7 %).

## 3. `perf stat`: the same instructions, 6 % fewer of them per cycle

Per iteration (Δ over 18.6–19.9 s of iterations; IPC exact; the per-iteration columns pair a criterion mean from
one process with a `perf stat` run of another, so they carry up to ±5 %: `align/off`'s two runs read 4.62 M and
4.81 M instructions per iteration while their 20 s totals differ by 1.6 %):

| bench | binary | run | instructions / iter | cycles / iter | **IPC** | branches / iter | branch misses / iter | L1i misses / iter |
|---|---|---|--:|--:|--:|--:|--:|--:|
| `plain` | `067702e` | 1 / 2 | 4.90 M / 5.08 M | 1.80 M / 1.86 M | **2.72 / 2.73** | 910 k / 943 k | 8 068 / 8 414 | 1 179 / 756 |
| `plain` | `a842767` | 1 / 2 | 4.78 M / 4.90 M | 1.85 M / 1.92 M | **2.58 / 2.56** | 890 k / 913 k | 7 797 / 8 045 | 615 / 976 |
| `l0` | `067702e` | 1 / 2 | 4.91 M / 4.91 M | 1.80 M / 1.80 M | **2.73 / 2.73** | 912 k / 913 k | 8 079 / 7 994 | 751 / 1 127 |
| `l0` | `a842767` | 1 / 2 | 4.97 M / 4.85 M | 1.93 M / 1.92 M | **2.58 / 2.53** | 925 k / 904 k | 8 137 / 8 041 | 653 / 667 |
| `off` | `067702e` | 1 / 2 | 4.92 M / 4.99 M | 1.80 M / 1.82 M | **2.73 / 2.74** | 914 k / 928 k | 8 071 / 8 278 | 1 247 / 801 |
| `off` | `a842767` | 1 / 2 | 4.82 M / 4.85 M | 1.87 M / 1.91 M | **2.57 / 2.54** | 899 k / 904 k | 7 924 / 7 971 | 969 / 580 |
| `l0/compiled` | `067702e` | 1 / 2 | 4.99 M / 4.96 M | 1.82 M / 1.82 M | **2.74 / 2.72** | 928 k / 920 k | 8 227 / 8 019 | 1 282 / 1 601 |
| `l0/compiled` | `a842767` | 1 / 2 | 4.86 M / 4.75 M | 1.89 M / 1.89 M | **2.57 / 2.52** | 905 k / 885 k | 7 946 / 7 923 | 455 / 528 |
| `l1` | `067702e` | 1 / 2 | 9.19 M / 9.37 M | 3.55 M / 3.65 M | **2.59 / 2.57** | 1.67 M / 1.70 M | 15 018 / 15 168 | 7 364 / 7 495 |
| `l1` | `a842767` | 1 / 2 | 9.38 M / 9.14 M | 3.72 M / 3.67 M | **2.52 / 2.49** | 1.71 M / 1.67 M | 15 135 / 14 998 | 1 492 / 1 510 |
| `plain` | `head` | 1 / 2 | 4.86 M / 4.76 M | 1.77 M / 1.76 M | **2.74 / 2.71** | 898 k / 880 k | 8 223 / 7 997 | 1 268 / 1 665 |
| `l0` | `head` | 1 / 2 | 4.75 M / 4.82 M | 1.75 M / 1.76 M | **2.72 / 2.74** | 878 k / 891 k | 8 063 / 7 985 | 1 332 / 1 400 |
| `off` | `head` | 1 / 2 | 4.82 M / 4.72 M | 1.77 M / 1.73 M | **2.73 / 2.73** | 891 k / 872 k | 8 159 / 7 879 | 1 341 / 1 367 |
| `l0/compiled` | `head` | 1 / 2 | 4.77 M / 4.88 M | 1.74 M / 1.79 M | **2.74 / 2.73** | 881 k / 901 k | 7 873 / 8 127 | 1 436 / 1 375 |
| `l1` | `head` | 1 / 2 | 8.63 M / 9.04 M | 3.35 M / 3.46 M | **2.57 / 2.61** | 1.60 M / 1.67 M | 15 388 / 15 688 | 6 532 / 5 986 |
| `plain` | `align` | 1 / 2 | 4.78 M / 4.74 M | 1.72 M / 1.71 M | **2.77 / 2.77** | 883 k / 876 k | 7 937 / 7 884 | 1 102 / 1 002 |
| `l0` | `align` | 1 / 2 | 4.78 M / 4.95 M | 1.70 M / 1.77 M | **2.81 / 2.79** | 883 k / 915 k | 8 053 / 8 153 | 441 / 760 |
| `off` | `align` | 1 / 2 | 4.62 M / 4.81 M | 1.66 M / 1.76 M | **2.78 / 2.73** | 854 k / 889 k | 7 603 / 7 922 | 827 / 800 |
| `l0/compiled` | `align` | 1 / 2 | 4.81 M / 4.78 M | 1.73 M / 1.72 M | **2.77 / 2.79** | 888 k / 883 k | 7 972 / 7 940 | 850 / 949 |
| `l1` | `align` | 1 / 2 | 8.85 M / 8.87 M | 3.35 M / 3.37 M | **2.64 / 2.63** | 1.64 M / 1.64 M | 15 267 / 15 241 | 1 636 / 1 312 |

From `067702e` to `a842767` the instructions per iteration do not grow on any bench (`plain` 4.90 / 5.08 M →
4.78 / 4.90 M, `l0` 4.91 / 4.91 → 4.97 / 4.85, `l1` 9.19 / 9.37 → 9.38 / 9.14: within the spread of the derived
count, and as often lower as higher), the branches and branch misses per iteration do not move (8.0–8.4 k misses
before, 7.8–8.1 k after), the instruction-cache misses are about one per 0.4 µs on both (nothing), and **the IPC
falls from 2.72–2.74 to 2.52–2.58 (−6 %) on all four `w3 w40` benches and from 2.57–2.59 to 2.49–2.52 (−3 %) on
`l1`**, on both runs of each. The clock is not it: `Δcycles / Δtask-clock` reads 3.93–4.10 GHz over all 40 pairs
with no pattern by binary (`067702e` 3.98–4.10, `a842767` 3.93–4.06, `head` 3.93–4.06, `align` 3.93–4.09; boost
is on, so the clock is not pinned, and IPC is clock-free). The same instructions taking 3–7 % more cycles per
iteration (`plain` run 1 +2.8 %, `l0` run 1 +7.3 %) with the same branch outcomes and no instruction-cache misses
points at the front end, where the code sits; §3.1 measures that directly. The within-`a842767` comparison says
the same: `l0` against `plain` is 4.97 / 4.85 M against 4.78 / 4.90 M instructions, the same.

### 3.1 The direct test: `a842767` rebuilt with another function alignment reads as `067702e`

The leaf's own definition of layout noise is "the same code under another link order or function alignment". So
`a842767`, the slow build, was rebuilt from the same source with every function on a 64-byte boundary
(`a842767-align`), and the three binaries ran again with the data-side and front-end counters (ratios of the
deltas over 20 s of iterations, run 1 / run 2):

| bench | binary | criterion µs (run 1 / run 2) | IPC | L1d misses per 1 000 instr. | dTLB misses per M instr. | front-end stall cycles | `ic_fetch_stall.ic_stall_any` |
|---|---|---|---|---|---|---|---|
| `plain` | `067702e` | 448.0 / 453.0 | 2.73 / 2.73 | 1.47 / 1.54 | 4.5 / 6.1 | 9.7 % / 9.8 % | 40.3 % / 40.2 % |
| `plain` | `a842767` | 466.7 / 475.5 | **2.58 / 2.58** | 1.67 / 1.40 | 2.9 / 4.9 | **11.6 % / 11.6 %** | 40.3 % / 40.2 % |
| `plain` | `a842767-align` | **445.9 / 442.1** | **2.75 / 2.73** | 1.28 / 1.40 | 3.0 / 4.9 | **9.2 % / 9.7 %** | 41.9 % / 41.7 % |
| `l0` | `067702e` | 450.3 / 452.2 | 2.74 / 2.72 | 1.58 / 1.51 | 4.3 / 4.7 | 9.8 % / 9.9 % | 40.3 % / 40.3 % |
| `l0` | `a842767` | 475.1 / 478.4 | **2.57 / 2.51** | 1.44 / 1.53 | 4.6 / 8.6 | **11.8 % / 12.4 %** | 40.3 % / 40.3 % |
| `l0` | `a842767-align` | **445.3 / 447.4** | **2.74 / 2.73** | 1.45 / 1.50 | 4.9 / 3.6 | **9.5 % / 9.7 %** | 42.4 % / 42.2 % |
| `l1` | `067702e` | 883.5 / 908.4 | 2.62 / 2.65 | 2.94 / 2.50 | 9.6 / 10.9 | 10.8 % / 10.3 % | 42.3 % / 42.3 % |
| `l1` | `a842767` | 932.0 / 932.6 | **2.52 / 2.52** | 2.48 / 2.43 | 10.2 / 11.2 | **10.9 % / 11.2 %** | 41.5 % / 41.5 % |
| `l1` | `a842767-align` | **872.8 / 872.4** | **2.67 / 2.67** | 2.48 / 2.53 | 14.7 / 12.5 | **9.5 % / 9.7 %** | 44.5 % / 44.3 % |

(`a842767-align`'s criterion means: `off` 440.1 / 448.9, `l0/compiled` 449.7 / 450.0. The IPCs of `067702e` and
`a842767` in this pass agree with §3's within 0.03 on `plain` and `l0`; on `l1`, `067702e` reads 2.62 / 2.65 here
against 2.59 / 2.57 there, up to 0.08 apart, and `a842767` 2.52 / 2.52 against 2.52 / 2.49. This pass's seven
events ran multiplexed at 83 % enabled time each, so its counts are perf's scaled estimates; §3's six ran at
100 %.) The same source as the slow build, with only the functions' alignment changed, reads **at or under
`067702e`** on every bench (`plain` −0.5 % / −2.4 % against `067702e`, `l0` −1.1 % / −1.1 %, `l1` −1.2 % /
−4.0 %), with the IPC back at 2.73–2.75 (`l1` 2.67, above both). The counters say part of where the lost cycles
were: the front-end stall cycles are 9.7–9.9 % of cycles on `067702e`, **11.6–12.4 %** on `a842767` and 9.2–9.7 %
on `a842767-align`. That rise is less than half of the loss: the IPC drop 2.73 → 2.58 (`plain`) is 5.8 % more
cycles for the same instructions, and the extra front-end stall cycles are about 2.6 % of the fast build's (11.6 %
of 1.058 against 9.7 %); on `l0` the figures are 7.5 % and about 3.2 %. Where the other half stalls, these counters
do not say (this CPU has no `stalled-cycles-backend`). The data-side counters do not move with the build (L1d
misses 1.28–1.67 per 1 000 instructions over the nine `w3 w40` cells, the lowest being `a842767-align`'s `plain`
run 1, dTLB misses under 15 per million; `ic_fetch_stall.ic_stall_any` is a broad counter, about 40–44 % on every
build, and does not separate them). Which function alignment is a lucky one is not the point: the point is that
the fix-up's code, under another alignment, has no 4–6 % in it.

### 3.2 A second layout sample: `a842767` with 32-byte function alignment

§3.1 is one alternative layout (its two runs are the same binary). A second: `a842767` rebuilt with
`-align-all-functions=5` (`a842767-align5`), criterion twice, then the third `perf stat` pass (six events, 100 %
enabled time) on both aligned rebuilds for all five benches and on the two original builds for the two benches
§3.1 had not run. Ratios of the deltas over 20 s of iterations, run 1 / run 2; the `067702e` and `a842767` rows of
`plain`, `l0` and `l1` are §3.1's:

| bench | binary | criterion µs (run 1 / run 2) | IPC | front-end stall cycles | L1d misses per 1 000 instr. | dTLB misses per M instr. |
|---|---|---|---|---|---|---|
| `plain` | `a842767-align` | 445.9 / 442.1 | 2.73 / 2.75 | 9.5 % / 9.0 % | 1.31 / 1.57 | 3.7 / 5.5 |
| `plain` | `a842767-align5` | 449.7 / 443.0 | 2.72 / 2.73 | 9.9 % / 9.8 % | 1.30 / 1.35 | 4.3 / 4.8 |
| `l0` | `a842767-align` | 445.3 / 447.4 | 2.74 / 2.74 | 9.5 % / 9.3 % | 1.45 / 1.53 | 6.0 / 4.5 |
| `l0` | `a842767-align5` | 450.9 / 450.9 | 2.73 / 2.73 | 9.8 % / 9.7 % | 1.35 / 1.47 | 4.5 / 4.5 |
| `off` | `067702e` | 451.4 / 454.2 | 2.73 / 2.72 | 9.5 % / 9.8 % | 1.63 / 1.55 | 3.6 / 3.2 |
| `off` | `a842767` | 471.3 / 477.9 | **2.57 / 2.56** | **11.9 % / 11.9 %** | 1.46 / 1.45 | 4.4 / 6.8 |
| `off` | `a842767-align` | 440.1 / 448.9 | 2.74 / 2.74 | 9.3 % / 9.4 % | 1.47 / 1.33 | 4.3 / 5.7 |
| `off` | `a842767-align5` | 444.5 / 449.1 | 2.73 / 2.73 | 10.0 % / 9.6 % | 1.36 / 1.50 | 4.8 / 4.5 |
| `l0/compiled` | `067702e` | 453.6 / 455.8 | 2.73 / 2.73 | 9.9 % / 9.8 % | 1.64 / 1.44 | 6.2 / 6.2 |
| `l0/compiled` | `a842767` | 470.3 / 479.4 | **2.57 / 2.56** | **11.8 % / 11.9 %** | 1.46 / 1.44 | 8.2 / 7.8 |
| `l0/compiled` | `a842767-align` | 449.7 / 450.0 | 2.76 / 2.72 | 8.9 % / 9.8 % | 1.47 / 1.49 | 4.7 / 7.5 |
| `l0/compiled` | `a842767-align5` | 449.5 / 452.8 | 2.72 / 2.72 | 9.9 % / 9.8 % | 1.85 / 2.32 | 5.4 / 4.7 |
| `l1` | `a842767-align` | 872.8 / 872.4 | 2.67 / 2.67 | 9.5 % / 9.7 % | 2.53 / 2.34 | 11.4 / 12.6 |
| `l1` | `a842767-align5` | **913.0 / 913.8** | **2.55 / 2.56** | **11.8 % / 11.4 %** | 2.16 / 2.58 | 10.8 / 11.4 |

(`a842767-align`'s IPC and stall share in this pass agree with §3.1's within 0.02 and 0.7 points, so the
multiplexing of §3.1 did not move them.) Two readings:

- **On the four `w3 w40` benches the second sample reads like the first:** `a842767-align5` is 443–453 µs
  against `067702e`'s 448–456 (−1.3 % to −0.1 % on the means of the two runs), IPC 2.72–2.73 against 2.72–2.74, front-end stall
  share 9.6–10.0 % against 9.5–9.9 %. Two of three layouts of the fix-up's source read as the fast build; the
  third, the one PR #123 happened to measure, reads 4–6 % over it with the IPC 6 % lower.
- **On `l1` the second sample does not:** 913 µs, between `067702e` (883 / 908) and `a842767` (932 / 933), with
  `a842767`'s IPC (2.55 against 2.52, `067702e` 2.62–2.65, `a842767-align` 2.67) and `a842767`'s front-end stall
  share (11.4–11.8 % against 10.9–11.2 %, the two fast layouts 9.5–10.8 %). The same binary is a fast layout for
  the `w3 w40` loop and a slow one for `l1`'s, whose hot loop is another function (`Disjunction::advance`).

The self-time shares of the two aligned rebuilds (the §4 method, the three symbols of the `w3 w40` benches and
`Disjunction::advance` on `l1`; 45 000–46 000 samples each): on `a842767-align`, `Postings::advance` /
`WordMatcher::advance` / `advance_to` read 13.03 / 10.11 / 10.36 % on `plain`, 13.22 / 10.03 / 10.21 on `l0`,
13.18 / 10.27 / 10.38 on `off`, 14.84 / 11.56 / 11.10 on `l0/compiled`, and on `l1` 9.59 / 7.43 / 6.59 with
`Disjunction::advance` 7.27; on `a842767-align5`, 13.48 / 10.75 / 10.07, 12.41 / 11.06 / 9.41, 13.43 / 10.33 /
10.28, 14.85 / 11.95 / 11.77, and on `l1` 9.79 / 7.56 / 6.17 with `Disjunction::advance` **8.67** (`067702e`
6.93, `a842767` 8.36, `a842767-align` 7.27). On the fast layouts the two functions that gained on `a842767` sit
between the `067702e` and the `a842767` shares (`Postings::advance` 12.50 → 14.99 there, 13.0–13.5 here), and on
`l1` the slow sample's gain is in `Disjunction::advance`, as on `a842767`: the extra cycles land in the bench's
hot loop whichever layout is the slow one, which is what §4 reads as a stall charged where the loop spends its time,
not as a property of those functions.

The `align` build (every function on a 64-byte boundary, the same source as `head`): the same instructions, IPC
2.73–2.81 against 2.71–2.74, `plain` −1.8 %, `l0` −1.8 % / −0.1 %. And `off` on that one binary read 420.6 in run
1 and 435.0 in run 2 (−3.3 %, intervals ±0.5 µs) with the same code at the same addresses: one process launch
differs from the next by 3 % (the image and the fixture's heap are placed by the loader and the allocator each
time). So in this session a relaunch moved a bench by 3 % and a rebuild by 5 %, both with the instruction count
unchanged, and the leaf's 4–6 % is of the rebuild's size.

## 4. The self-time profile: the cycles went to two untouched functions

Self-time shares of the three largest symbols of the `w3 w40` benches (`Postings::advance` /
`WordMatcher::advance` / `advance_to`), per bench (`cycles:u`, `--no-children`); `l1`'s row adds
`Disjunction::advance`, its own third symbol, as a fourth column:

| bench | `067702e` | `a842767` | `head` | `align` |
|---|---|---|---|---|
| `plain` | 12.50 / 11.18 / 10.35 | **14.99 / 12.44** / 10.72 | 11.99 / 9.16 / 8.99 | 11.84 / 9.27 / 9.02 |
| `l0` | 12.47 / 10.89 / 10.15 | **14.79 / 11.92** / 10.37 | 11.74 / 9.67 / 8.84 | 11.61 / 9.00 / 8.82 |
| `off` | 12.68 / 11.11 / 10.23 | **14.64 / 12.33** / 10.31 | 11.90 / 9.25 / 9.08 | 11.89 / 9.13 / 9.05 |
| `l0/compiled` | 14.00 / 12.50 / 11.68 | **16.62 / 14.14** / 11.50 | 11.83 / 9.22 / 9.02 | 11.97 / 9.22 / 9.44 |
| `l1` (+ `Disjunction::advance`) | 9.21 / 7.59 / 6.49 / 6.93 | **10.24** / 7.41 / 6.28 / **8.36** | 9.05 / 7.53 / 5.98 / 5.97 | 8.97 / 6.79 / 6.01 / 6.44 |

In cycles per iteration (`plain`, run 1 of §3: 1 798 857 before, 1 849 331 after), `Postings::advance` costs
225 k → 277 k (+23 %), `WordMatcher::advance` 201 k → 230 k (+14 %), and everything else together 1 373 k → 1 342 k
(−2 %): the net move (+50 k) is those two functions' +81 k less 31 k spread over the rest, which includes the two
whose codegen changed (§5: `field_hits` 4.22 → 3.32 % on `plain`, 4.23 → 3.51 on `l0`, 4.11 → 3.39 on `off`, 5.01
→ 3.81 on `l0/compiled`, 3.21 → 2.80 on `l1`; `Conjunction<PhrasePostings>::align` is not on these benches' path).
The two gainers are the posting-list step and the matcher's advance, which the fix-up's diff does not touch
(`segment/read/postings.rs` and `search/word.rs` are not in it); `cycles:u` without precise sampling can charge a
stall to the instruction after a return, so a shift between a callee and its caller is partly attribution, which is
why the net, not the two gains alone, is the number. On `l1` the gainers are `Postings::advance` (9.21 → 10.24 %)
and `Disjunction::advance` (6.93 → 8.36 %), while `WordMatcher::advance` reads 7.59 → 7.41: the same kind of move
on that bench's own hot loop. No symbol of the cascade (`db/relaxed`) reaches 0.3 % in any `l0` profile, before or
after, and at `head` the `l0`, `off` and `plain` profiles list the same symbols within 0.5 points of each other
(`WordMatcher::advance` 9.67 / 9.25 / 9.16, `advance_to` 8.84 / 9.08 / 8.99, `Postings::entry` 3.99 / 3.58 / 3.71).

## 5. The machine code: the same code at other addresses

`nm -S` and `objdump` of the hot functions in the two binaries (sizes in bytes; "same" = the same instruction
sequence with the same immediates and displacements, the only differing operands being `%rip`-relative
displacements to the GOT or to data, which move with the image; "differs" = another instruction sequence):

| function | `067702e` address, size, address mod 64 | `a842767` address, size, address mod 64 | code |
|---|---|---|---|
| `Postings::advance` | `0x39cf30`, 988, **48** | `0x319a90`, 988, **16** | same (234 instructions; 2 `call *…(%rip)` displacements differ) |
| `WordMatcher::advance` | `0x36d070`, 1 738, **48** | `0x3b2580`, 1 738, **0** | same (393; 4 `%rip`-relative displacements differ) |
| `persia_format::postings::advance_to` | `0x3f8980`, 182, **0** | `0x3faab0`, 182, **48** | same (50; none differ) |
| `Postings::entry` | `0x39bf80`, 3 333, 0 | `0x318ae0`, 3 333, 32 | same (705; 17 `%rip`-relative displacements differ) |
| `Reader::read_postings_block` | `0x3f66a0`, 1 174, 32 | `0x3f87d0`, 1 174, 16 | same (321; none differ) |
| `Conjunction<Box<dyn Matcher>>::align` (3.1–4.0 % on the `w3 w40` benches) | `0x3651e0`, 316, 32 | `0x2ec9b0`, 316, 48 | same (96; none differ) |
| `WordMatcher::field_hits` | `0x35ee80`, 1 020, 0 | `0x39ef60`, 1 006, 32 | **differs** (231 against 227 instructions: the compiler's codegen of an untouched function changed with the crate's partitioning); its share fell (§4) |

Of the seven hot functions checked, six are the same code and one (`field_hits`, whose share fell) is not; a
`Conjunction<PhrasePostings>::align` monomorphization (276 against 1 085 bytes, a different inlining) differs
too, but phrase matchers are not on these benches' path. The two functions that took the cycles are the same code,
linked 0.5 MB (`Postings::advance`) and 0.28 MB (`WordMatcher::advance`) away at a different offset within their
cache lines (from 48 to 16 bytes past a 64-byte boundary, and from 48 to 0).

Where the same functions land in the two aligned rebuilds (the same `nm` and strict diff; "same as `a842767`" =
the strict diff against `067702e` has the same differing lines as `a842767`'s, i.e. the aligned rebuilds carry
`a842767`'s code):

| function | `067702e` mod 64 | `a842767` mod 64 | `a842767-align` address, mod 64 | `a842767-align5` address, mod 64 | code |
|---|---|---|---|---|---|
| `Postings::advance` | 48 | 16 | `0x328b40`, **0** | `0x31f040`, **0** | same as `a842767` |
| `WordMatcher::advance` | 48 | **0** | `0x3c63c0`, **0** | `0x3b94e0`, **32** | same as `a842767` |
| `persia_format::postings::advance_to` | 0 | 48 | `0x4124c0`, 0 | `0x402ea0`, 32 | same |
| `Postings::entry` | 0 | 32 | `0x327b40`, 0 | `0x31e080`, 0 | same as `a842767` |
| `Reader::read_postings_block` | 32 | 16 | `0x40ff00`, 0 | `0x400ac0`, 0 | same |
| `Conjunction<Box<dyn Matcher>>::align` | 32 | 48 | `0x2f95c0`, 0 | `0x2f12c0`, 0 | same |
| `WordMatcher::field_hits` | 0 | 32 | `0x3b2380`, 0 | `0x3a5ba0`, 32 | `a842767`'s codegen |

The offsets of the two functions that took the cycles do not sort the layouts. `WordMatcher::advance` sits at 0
in `a842767` (slow) and in `a842767-align` (fast); `Postings::advance` sits at 0 in `a842767-align` and in
`a842767-align5`, which is fast on the `w3 w40` benches and slow on `l1` (§3.2); `067702e` has both at 48 and is
fast. The offset of a function's entry is one of several things a layout changes (which branches of a loop share a
32-byte fetch window, how its µop-cache lines fall, where the functions it calls sit relative to it, what shares
its branch-predictor sets), and the entry offsets alone, which is all this table measures, do not explain the three
fast and one and a half slow layouts. What the table does say stands: the code is the same in all four.

## 6. Conclusion, and what it means for the release benches (15.1)

**The 4–6 % is not the fix-up's code; it is layout-dependent, and the mechanism is not isolated.** Not the
fix-up's code: it added no instructions to `l0`, `l0/compiled`, `l1` or `plain` (§3), the IPC of the same
instruction stream fell 6 % (3 % on `l1`) with the branch outcomes and the data-side counters unchanged (§3,
§3.1), `plain`, which never enters the cascade or the compiler, moved with the three (§2), and the machine code of
the hot functions is the same in every build (§5). Layout-dependent: the slow build's own source rebuilt with
64-byte function alignment reads at or under the fast build on every bench, with the IPC and the front-end stall
share back at the fast build's (§3.1), and rebuilt with 32-byte alignment reads as the fast build on the four
`w3 w40` benches and between the two on `l1` (§3.2): three layouts of one source, two fast and one slow on the
`w3 w40` loop, with `l1` sorting them differently. Not isolated: the front-end stall counter carries less than half
of the lost cycles (§3.1), the hot functions' cache-line offsets do not sort the fast and slow layouts (§5), and
this CPU has no back-end stall counter, so which structure (fetch window, µop cache, predictor) the slow layout
trips is not named here. In this session a rebuild moved these benches by 5 % and a relaunch of one binary by 3 %
(§3's `align/off`), both with the instruction count unchanged. At today's head there is no residual at all (§2).
ROADMAP 15.2.7 asked for the cause or for layout noise shown as "the same code under another link order or
function alignment"; the second is what §3.1 and §3.2 show. Closed by this finding; no code changes.

What this finding proposes for the release benches of 15.1 and for every before/after this batch records (a
proposal, not a rule adopted anywhere yet): a change of under about 5 % on a bench of this shape, read from one
build against another, is not a result unless its instruction count moved with it (`perf stat`, two runs, the IPC
column) or the self-time profile names the function. A `-C llvm-args=-align-all-functions=6` build is not a fix,
only another sample of the layout (at head it moves `plain` −1.8 % and leaves the 3 % launch-to-launch spread; on
`a842767` both alignments landed well on the `w3 w40` benches and one of them on `l1`, §3.1–3.2); the instruction count is the measure to keep beside the time.
