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
