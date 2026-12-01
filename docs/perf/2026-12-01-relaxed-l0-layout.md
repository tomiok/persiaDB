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
   derived count adds (criterion's mean is from another process of the same binary).
3. **Self time by symbol:** `perf record -e cycles:u -F 4000 -D 4000 -o <file> -- <binary> --bench --exact --profile-time 10 <bench>`
   (the delay skips the setup and the warm-up), then `perf report --no-children --sort sym -g none --stdio`.
   User-space symbols come from the bench binary (not stripped; Rust names demangled by perf); no call graph (the
   `bench` profile has no frame pointers, and self time is what the question needs); `cycles:u`, so no kernel
   samples. 46 000–69 000 samples per profile.
4. **The machine code:** `nm -S --demangle` for the address and size of each hot function in `067702e` and
   `a842767`, `objdump -d --start-address --stop-address` of its body with addresses, immediates and symbol
   targets masked, and `diff` of the two bodies.

Raw outputs: `/tmp/persia-wave8/a1/l7/` on the 15.2.8 machine (criterion's saved baselines in
`target/criterion/search_relaxed/*/{head,align,c067702e,ca842767}-r{1,2}/`), kept uncommitted.

## 2. Criterion: the pair reproduces, and head has no residual (µs, run 1 / run 2; criterion's 95 % interval ±0.3–1.5 µs)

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

Per iteration (Δ over 20 s of iterations; IPC exact, the others ±1–3 %):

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
4.78 / 4.90 M, `l0` 4.91 / 4.91 → 4.97 / 4.85, `l1` 9.19 / 9.37 → 9.38 / 9.14: within the ±1–3 % of the derived
count, and as often lower as higher), the branches and branch misses per iteration do not move (8.0–8.4 k misses
before, 7.8–8.1 k after), the instruction-cache misses are about one per 0.4 µs on both (nothing), and **the IPC
falls from 2.72–2.74 to 2.52–2.58 (−6 %) on all four `w3 w40` benches and from 2.57–2.59 to 2.49–2.52 (−3 %) on
`l1`**, on both runs of each. The same instructions taking 5 % more cycles with the same branch outcomes and no
cache misses is the front end: where the code sits. The within-`a842767` comparison says the same: `l0` against
`plain` is 4.97 / 4.85 M against 4.78 / 4.90 M instructions, the same.

The `align` build (every function on a 64-byte boundary, the same source as `head`): the same instructions, IPC
2.77–2.81 against 2.71–2.74 (+2 %), `plain` −1.8 %, `l0` −1.0 % / −0.1 %. And `off` on that one binary read 420.6
in run 1 and 435.0 in run 2 (−3.3 %, intervals ±0.5 µs) with the same code at the same addresses: one process
launch differs from the next by 3 % (the image and the fixture's heap are placed by the loader and the allocator
each time). So a single-build spread of 3 % and a rebuild's spread of 5 % are both placement, and the leaf's 4–6 %
is of the rebuild's size.

## 4. The self-time profile: the cycles went to two untouched functions

Self-time shares of the three largest symbols (`Postings::advance` / `WordMatcher::advance` / `advance_to`), per
bench (`cycles:u`, `--no-children`):

| bench | `067702e` | `a842767` | `head` | `align` |
|---|---|---|---|---|
| `plain` | 12.50 / 11.18 / 10.35 | **14.99 / 12.44** / 10.72 | 11.99 / 9.16 / 8.99 | 11.84 / 9.27 / 9.02 |
| `l0` | 12.47 / 10.89 / 10.15 | **14.79 / 11.92** / 10.37 | 11.74 / 9.67 / 8.84 | 11.61 / 9.00 / 8.82 |
| `off` | 12.68 / 11.11 / 10.23 | **14.64 / 12.33** / 10.31 | 11.90 / 9.25 / 9.08 | 11.89 / 9.13 / 9.05 |
| `l0/compiled` | 14.00 / 12.50 / 11.68 | **16.62 / 14.14** / 11.50 | 11.83 / 9.22 / 9.02 | — |
| `l1` | 9.21 / 7.59 / 6.93 | **10.24 / 8.36** / 7.41 | 9.05 / 7.53 / 5.98 | — |

In cycles per iteration (`plain`, run 1 of §3: 1 798 857 before, 1 849 331 after), `Postings::advance` costs
225 k → 277 k (+23 %), `WordMatcher::advance` 201 k → 230 k (+14 %), and everything else together 1 373 k → 1 342 k
(−2 %): the whole of the move is in those two functions, the posting-list step and the matcher's advance, which
the fix-up's diff does not touch (`segment/read/postings.rs`, `search/word.rs` are not in it). No symbol of the
cascade (`db/relaxed`) reaches 0.3 % in any `l0` profile, before or after, and at `head` the `l0`, `off` and
`plain` profiles are the same list to the second decimal.

## 5. The machine code: the same bytes at other addresses

`nm -S` and `objdump` of the hot functions in the two binaries (sizes in bytes; "same" = the bodies' instruction
sequences are identical once addresses, immediates and symbol targets are masked):

| function | `067702e` address, size, address mod 64 | `a842767` address, size, address mod 64 | code |
|---|---|---|---|
| `Postings::advance` | `0x39cf30`, 988, **48** | `0x319a90`, 988, **16** | same (234 instructions) |
| `WordMatcher::advance` | `0x36d070`, 1 738, **48** | `0x3b2580`, 1 738, **0** | same (393) |
| `persia_format::postings::advance_to` | `0x3f8980`, 182, **0** | `0x3faab0`, 182, **48** | same (50) |
| `Postings::entry` | `0x39bf80`, 3 333, 0 | `0x318ae0`, 3 333, 32 | same (705) |
| `Reader::read_postings_block` | `0x3f66a0`, 1 174, 32 | `0x3f87d0`, 1 174, 16 | same (321) |
| `WordMatcher::field_hits` | `0x35ee80`, 1 020, 0 | `0x39ef60`, 1 006, 32 | differs (231 against 227 instructions: the compiler's codegen of an untouched function changed with the crate's partitioning); its share fell, 4.22 → 3.32 % |

The two functions that took the cycles are byte-for-byte the same code, linked 0.5 MB apart at a different
offset within their cache lines (`Postings::advance` from 48 to 16 bytes past a 64-byte boundary,
`WordMatcher::advance` from 48 to 0). Each is a loop of a few hundred instructions whose hot path spans several
32-byte fetch windows; which branches share a window, and how the µop cache lines fall, is what the offset changes.

## 6. Conclusion, and what it means for the release benches (15.1)

**The 4–6 % is layout noise, shown.** The fix-up added no instructions to `l0`, `l0/compiled`, `l1` or `plain`
(§3), moved the cycles into two functions it did not touch whose machine code is identical in the two builds (§4,
§5), and lowered the IPC of the same instruction stream by 6 % (§3). A rebuild that changes the link order moves
these benches by up to 5 %; a relaunch of the same binary by up to 3 % (§3's `align/off`). At today's head there is
no residual at all (§2). ROADMAP 15.2.7 is closed by this finding; no code changes.

For the release benches of 15.1 and for every before/after this batch records: a change of under about 5 % on a
bench of this shape, read from one build against another, is not a result unless its instruction count moved with
it (`perf stat`, two runs, the IPC column) or the self-time profile names the function. A `-C
llvm-args=-align-all-functions=6` build does not remove the effect (it moves `plain` −1.8 % and leaves the 3 %
launch-to-launch spread), so it is not a fix, only another sample; the instruction count is the measure to keep
beside the time.
