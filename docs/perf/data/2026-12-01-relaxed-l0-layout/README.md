# Raw data of `docs/perf/2026-12-01-relaxed-l0-layout.md` (ROADMAP 15.2.7)

What backs the finding's tables, taken from the session's scratch directory on the 15.2.8 machine
(`/tmp/persia-wave8/a1/l7/`). Everything here is text; the finding names the command line of each kind of file in
its §1. Nothing in this directory is a product claim (BENCHMARKS.md §1, §12).

| file | backs | content |
|---|---|---|
| `perf-stat-s3.csv` | §3 | every `perf stat -x,` output of the first pass (six events, 100 % enabled time): `head`, `align`, `c067702e`, `ca842767` × five benches × `--profile-time` 1 s and 21 s × two repetitions, one row per event (`value,unit,event,enabled_ns,enabled_pct` as perf prints them) |
| `perf-stat-s3.1.csv` | §3.1 | the second pass (seven events, multiplexed at 83 %): `c067702e`, `ca842767`, `ca842767align` × `plain`, `l0`, `l1` × 1 s / 21 s × two repetitions |
| `perf-stat-s3.2.csv` | §3.2 | the third pass (six events, 100 %): `ca842767align` and `ca842767align5` × five benches, `c067702e` and `ca842767` × `off`, `l0/compiled` (the two benches §3.1 did not run) × 1 s / 21 s × two repetitions |
| `criterion-means.csv` | §2, §3, §3.1, §3.2 | criterion's `estimates.json` of every saved baseline (`<label>-r<n>`): mean, its 95 % interval and the median, in ns |
| `self-time/<label>-<bench>.txt` | §4 | the `perf report --no-children --sort sym -g none --percent-limit 0.3` list of each profile, header dropped, top 30 symbols; the sample count of each profile in its second line |
| `machine-code/nm-hot-functions.txt` | §5 | address, size, address mod 64, instruction count and strict-diff line count against `067702e` of the seven hot functions, in every binary; the script that made it appended |
| `machine-code/<build>.strict.<function>.asm` | §5 | the body of each hot function in `067702e` and `a842767` from `objdump -d --no-show-raw-insn`, with only the call/jump targets (`TARGET`) and the `<symbol>` comments (`<SYM>`) masked; `diff` two of them to reproduce the table's "same" / "differs" |
| `binaries.sha256` | §1 | SHA-256 of the six bench binaries |

Labels: `head` = `5d9b56c`, `align` = `5d9b56c` with `-C llvm-args=-align-all-functions=6`, `c067702e` = `067702e`,
`ca842767` = `a842767`, `ca842767align` = `a842767` with `-align-all-functions=6`, `ca842767align5` = `a842767`
with `-align-all-functions=5`. Bench names in the CSVs use `-` for `/` (`l0-compiled` is `search_relaxed/l0/compiled`).

Per-iteration numbers (§3's table) are `Δ(21 s − 1 s) / iterations`, `iterations = Δtask-clock / criterion mean`
of the same repetition's `criterion-means.csv` row; IPC is `Δinstructions / Δcycles`; §3.1's and §3.2's ratios are
of the same deltas.

Left out: the `perf record` data files (82 MB, the lists above are their `perf report`), the bench binaries (9.5 MB
each; their hashes are here, and each rebuilds from its commit with the command line in the finding's §1), criterion's
full sample files, and the build logs.
