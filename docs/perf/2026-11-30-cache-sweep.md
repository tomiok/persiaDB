# Finding: block cache hit rate against capacity at the 200k tier (ROADMAP 15.2.21)

Status: measurement only, 2026-11-30. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12). Every
number names its run or file; nothing here is a product claim, and **nothing here changes a default**: the block
cache's default stays 8 MiB (`BlockCache::DEFAULT_CAPACITY`, SPEC §10.6), and the size this data suggests is
written in §5 as text, as input to ROADMAP 15.2.4, which decides with its own eligible evidence and a SPEC/ADR note.

## 1. Facts: what was run

- **Head**: `06ce33c969dae503d21bb0c661a100a5b7979c9f` (this branch after 15.2.20: a hit with `projection: "none"`
  reads no `DocStore` row), tree clean of source changes (the one untracked path was the frame-pointer build
  directory `benches/compare/target-fp/`, removed afterwards).
- **Index**: `benches/compare/data/work/profile-persia/bench.persia`, 81 739 400 bytes, 6 segments, built by
  `adapter-persia trial` from the eligible run `2026-11-30-200k-7f3fdd271b5b`'s own `rep5-try0-persia.config.json`
  with `correctness_only: true` (the index of `docs/perf/2026-11-30-root-profile.md`).
- **Command** (`/tmp/persia-wave8/sweep.sh`, the loop below), persia rows only, Tantivy and Meilisearch not run:
  `adapter-persia profile --dir data/work/profile-persia --queries data/msmarco/200k/queries-1.jsonl --kinds <row>
  --passes 20 --warmup-passes 2 --options '{"block_cache_bytes": <size>, "projection": "<projection>"}'` for every
  size in 0, 1, 4, 8 (the default), 16, 32, 64, 128, 256 MiB, row in `term`, `and`, projection in `none` (the
  harness's), `all`, **two repetitions** of the whole grid (72 runs, each a new process and a fresh cache: 2
  warm-up passes, then 20 timed passes over the row's 200 queries, 4 000 timed queries). The latencies are the
  `profile` subcommand's: context, never a measured row. Hits and misses are `Db::block_cache_stats` read after
  the warm-up passes and after the timed passes; the tables show the timed passes' difference per timed query.
- **Machine**: AMD Ryzen 5 3600, governor `performance` on every CPU (read back at the start), 1-minute load 0.99
  at the start and 1.0–1.16 during the grid (the sweep's own process: a `term` run keeps 2–3 cores busy, so the
  average rises above 1 by itself; no other process ran), `k10temp` Tctl 66 °C at the start, 78 °C at the end,
  under the harness's 90 °C disturbance limit. Start 01:46:24, end 01:49:18 (−03:00), perf records included.
- **Outputs**: the 72 `profile` outputs and the 36 `perf.data` files were kept under `/tmp/persia-wave8/sweep/` on the
  machine and are not committed (git-ignored results of a `profile`, not a `compare run`); the tables of §2 and §3 are
  their record, built from them by the two scripts beside `sweep.sh`.
- **Eligibility, stated plainly**: this is not a `compare run`, so the driver's eligibility block does not exist
  for it; the conditions it would check are the ones above (governor, a quiet start, a clean sha, repetitions).

## 2. Facts: the grid (rep 1 / rep 2; misses and hits per timed query; hit rate over the timed passes)


### `term`, projection `none`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.847 / 0.852 | 1.166 / 1.173 | 63.9 / 63.9 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.611 / 0.618 | 0.984 / 0.972 | 38.5 / 38.5 | 25 | 39.8 % | 66, 1047951 |
| 4 MiB | 0.397 / 0.402 | 0.743 / 0.747 | 25.5 / 25.4 | 38 | 60.2 % | 258, 4193679 |
| 8 MiB | 0.201 / 0.207 | 0.531 / 0.529 | 13.8 / 13.8 | 50 | 78.4 % | 518, 8379280 |
| 16 MiB | 0.131 / 0.14 | 0.421 / 0.424 | 5.4 / 5.4 | 59 | 91.5 % | 1031, 16770447 |
| 32 MiB | 0.118 / 0.12 | 0.427 / 0.434 | 0 / 0 | 64 | 100 % | 1472, 23854057 |
| 64 MiB | 0.122 / 0.121 | 0.431 / 0.42 | 0 / 0 | 64 | 100 % | 1472, 23854057 |
| 128 MiB | 0.121 / 0.119 | 0.43 / 0.436 | 0 / 0 | 64 | 100 % | 1472, 23854057 |
| 256 MiB | 0.12 / 0.118 | 0.426 / 0.438 | 0 / 0 | 64 | 100 % | 1472, 23854057 |

### `term`, projection `all`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.767 / 0.766 | 1.071 / 1.054 | 64.2 / 64.2 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.593 / 0.578 | 0.928 / 0.899 | 40.1 / 40.2 | 24 | 37.5 % | 65, 1035584 |
| 4 MiB | 0.507 / 0.51 | 0.822 / 0.843 | 31.9 / 31.9 | 32 | 50.2 % | 257, 4181312 |
| 8 MiB | 0.445 / 0.445 | 0.722 / 0.723 | 24.6 / 24.6 | 40 | 61.7 % | 515, 8382957 |
| 16 MiB | 0.39 / 0.389 | 0.637 / 0.643 | 17.7 / 17.7 | 46 | 72.4 % | 1028, 16765248 |
| 32 MiB | 0.334 / 0.329 | 0.627 / 0.622 | 11.2 / 11.2 | 53 | 82.5 % | 2059, 33543068 |
| 64 MiB | 0.127 / 0.127 | 0.464 / 0.453 | 0 / 0 | 64 | 100 % | 2862, 46691627 |
| 128 MiB | 0.128 / 0.126 | 0.466 / 0.447 | 0 / 0 | 64 | 100 % | 2862, 46691627 |
| 256 MiB | 0.128 / 0.128 | 0.447 / 0.452 | 0 / 0 | 64 | 100 % | 2862, 46691627 |

### `and`, projection `none`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.541 / 0.54 | 1.182 / 1.172 | 73.2 / 73.2 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.444 / 0.43 | 1.067 / 1.046 | 56.6 / 56.6 | 17 | 22.7 % | 66, 1047359 |
| 4 MiB | 0.384 / 0.383 | 0.884 / 0.896 | 41.3 / 41.3 | 32 | 43.6 % | 260, 4185984 |
| 8 MiB | 0.295 / 0.296 | 0.751 / 0.748 | 29.8 / 29.8 | 43 | 59.3 % | 524, 8379803 |
| 16 MiB | 0.178 / 0.182 | 0.547 / 0.569 | 13.3 / 13.3 | 60 | 81.8 % | 1038, 16775068 |
| 32 MiB | 0.099 / 0.1 | 0.428 / 0.433 | 0 / 0 | 73 | 100 % | 1784, 28979690 |
| 64 MiB | 0.096 / 0.097 | 0.424 / 0.421 | 0 / 0 | 73 | 100 % | 1784, 28979690 |
| 128 MiB | 0.096 / 0.099 | 0.419 / 0.437 | 0 / 0 | 73 | 100 % | 1784, 28979690 |
| 256 MiB | 0.096 / 0.096 | 0.424 / 0.427 | 0 / 0 | 73 | 100 % | 1784, 28979690 |

### `and`, projection `all`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.492 / 0.492 | 1.098 / 1.09 | 73.3 / 73.3 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.416 / 0.41 | 0.987 / 0.949 | 57.1 / 57.1 | 16 | 22.1 % | 64, 1034800 |
| 4 MiB | 0.392 / 0.386 | 0.879 / 0.878 | 43.4 / 43.4 | 30 | 40.9 % | 259, 4183425 |
| 8 MiB | 0.368 / 0.36 | 0.834 / 0.842 | 33.9 / 33.9 | 39 | 53.8 % | 523, 8377244 |
| 16 MiB | 0.307 / 0.307 | 0.727 / 0.725 | 21.1 / 21.1 | 52 | 71.3 % | 1035, 16765852 |
| 32 MiB | 0.246 / 0.248 | 0.676 / 0.67 | 9.1 / 9.1 | 64 | 87.6 % | 2059, 33543068 |
| 64 MiB | 0.1 / 0.1 | 0.457 / 0.459 | 0 / 0 | 73 | 100 % | 2722, 44405660 |
| 128 MiB | 0.1 / 0.101 | 0.461 / 0.469 | 0 / 0 | 73 | 100 % | 2722, 44405660 |
| 256 MiB | 0.101 / 0.1 | 0.46 / 0.481 | 0 / 0 | 73 | 100 % | 2722, 44405660 |

Reading the columns: `entries, bytes at the end` is what the cache held after the timed passes (an entry is one
decoded 16 KiB block, SPEC §5.2, or a dictionary item); once it stops growing between sizes, the row's whole
working set of 200 queries is cached and the misses are 0.

### 2.1 What reproduces

Every p50 of the grid repeats within 0.015 ms between the two repetitions (the largest gaps: `term/all` at 1 MiB,
0.593 against 0.578; `and/none` at 1 MiB, 0.444 against 0.430; `term/none` at 16 MiB, 0.131 against 0.140; every
other cell within 0.009), every p99 within 0.038 ms (the largest: `and/all` at 1 MiB, 0.987 against 0.949; the next,
`term/all` at 1 MiB, 0.029; every cell from 8 MiB on within 0.022), and the misses per query are identical to the
first decimal in 34 of the 36 cells and 0.1 apart in the other two (`term/none` at 4 MiB, 25.5 against 25.4;
`term/all` at 1 MiB, 40.1 against 40.2): the same queries over the same index decode the same blocks.

### 2.2 Facts the grid states

1. **At the 8 MiB default a warm run still misses.** `term/none` 13.8 misses per query (hit rate 78 %), `and/none`
   29.8 (59 %); with `all` 24.6 and 33.9. The decoded working set of one row's 200 queries is 23.9 MB (`term/none`,
   1 472 blocks), 29.0 MB (`and/none`), 46.7 MB (`term/all`), 44.4 MB (`and/all`): 3–6 times the default.
2. **The working set fits from 32 MiB (`none`) and 64 MiB (`all`)**, and the latency stops moving there: `term/none`
   p50 0.118–0.122 ms and p99 0.42–0.44 from 32 MiB on; `and/none` p50 0.096–0.100, p99 0.42–0.44; `term/all`
   0.127–0.128 / 0.45–0.47 from 64 MiB; `and/all` 0.100–0.101 / 0.46–0.48. 128 and 256 MiB add nothing.
3. **The cost per miss.** The slope from 0 (every read a miss) to the cached size: `term/none` (0.847 − 0.120) / 63.9
   = **11.4 µs per miss**, `term/all` 10.0 µs, `and/none` 6.1 µs, `and/all` 5.3 µs (the `and` row's lists run on the
   pool, so part of its decodes overlap). A miss is one framed block decoded (zstd) and CRC-checked.
4. **Against the 8 MiB default, at this head** (the `none` rows, the harness's): `term` p50 0.201 → 0.118 ms (−41 %)
   and p99 0.531 → 0.427 (−20 %) with the working set cached; `and` p50 0.295 → 0.099 (−66 %), p99 0.751 → 0.428
   (−43 %).
5. **Read against Tantivy's eligible row** (`2026-11-30-200k-7f3fdd271b5b`: `term` 0.085 / 0.124, `and` 0.078 / 0.227
   ms), context only: at 8 MiB `term` 2.4x / 4.3x and `and` 3.8x / 3.3x; with the working set cached `term` 1.4x /
   3.4x and `and` 1.3x / 1.9x. So the cache size alone does not close area 1's exit (`term` p99 stays above 3x: the
   long-list walk, 15.2.18's territory), and it is the largest remaining fixed cost of both rows.
6. **`projection: "all"` after 15.2.20** costs 0.01 ms more than `none` at p50 once cached (the 10 rows' CBOR
   decode) and about 23 MB more working set (the rows' blocks).
7. **With a cache under 4 MiB, `none` is slower than `all` at this head**, that is, slower than the row path
   15.2.20 replaced (the `all` rows still take it): cache 0, `term` 0.847 against 0.767 ms at p50 and `and` 0.541
   against 0.492; 1 MiB, `term` 0.611 against 0.593 and `and` 0.444 against 0.416 (the p99s the same way: 1.166
   against 1.071, 1.182 against 1.098 at 0). From 4 MiB `none` is the faster (`term` 0.397 against 0.507, `and`
   0.384 against 0.392) and the gap grows with the cache. The misses per query are about the same on both paths
   (0: 63.9 against 64.2 and 73.2 against 73.3; 1 MiB: 38.5 against 40.1 and 56.6 against 57.1, `none` fewer), so
   each miss of the `none` path costs more than one of the row path; §3 reads the same (no cache: the `IdList`'s
   decodes 46.4 % of `term`'s samples against the rows' 42.5 %, zstd 45.4 % against 40.9 %). Why is in §4.

## 3. Facts: where the decodes go at each size (`perf record` of the frame-pointer build, one run per cell)

`perf record -F 2000 -g -D 700` of the same `profile` command (20 passes) on a frame-pointer build of the adapter at
the same head (`RUSTFLAGS="-C force-frame-pointers=yes"`, `CARGO_TARGET_DIR=benches/compare/target-fp`), collapsed
with `inferno-collapse-perf`; each column is the share of all CPU samples of the process (the calling thread and
rayon's workers) whose stack holds a `BlockCache::get_item` miss decoding a block of that owner (the nearest
engine frame above it), and the last column the share inside zstd. The method and its limits are those of
`docs/perf/2026-11-30-root-profile.md` §2 (kernel frames unresolved, zstd's C frames may lose their chain).

| cache | row | projection | `DocStore` row (`Segment::document`) | `IdList` + `BlobRefs` (`id_of`, `blob_ref`) | postings | term info | columns, norms | every decode (`BlockCache::get_item`) | zstd |
|---|---|---|---|---|---|---|---|---|---|
| 0 | `term` | `none` | 0.0 % | 46.4 % | 1.8 % | 0.7 % | 1.2 % | 50.1 % | 45.4 % |
| 0 | `term` | `all` | 42.5 % | 0.0 % | 1.9 % | 1.0 % | 1.0 % | 46.4 % | 40.9 % |
| 0 | `and` | `none` | 0.0 % | 42.4 % | 4.8 % | 2.7 % | 1.6 % | 51.5 % | 41.5 % |
| 0 | `and` | `all` | 38.5 % | 0.0 % | 5.0 % | 3.0 % | 1.8 % | 48.3 % | 36.9 % |
| 1 MiB | `term` | `none` | 0.0 % | 34.0 % | 4.1 % | 1.8 % | 0.8 % | 40.7 % | 32.2 % |
| 1 MiB | `term` | `all` | 31.2 % | 0.0 % | 4.0 % | 1.8 % | 0.7 % | 37.8 % | 28.8 % |
| 1 MiB | `and` | `none` | 0.0 % | 31.0 % | 10.3 % | 5.0 % | 2.4 % | 48.7 % | 29.1 % |
| 1 MiB | `and` | `all` | 27.6 % | 0.0 % | 10.3 % | 5.3 % | 2.0 % | 45.2 % | 25.1 % |
| 4 MiB | `term` | `none` | 0.0 % | 22.8 % | 4.8 % | 2.7 % | 0.5 % | 30.8 % | 21.2 % |
| 4 MiB | `term` | `all` | 26.2 % | 0.0 % | 4.4 % | 2.4 % | 0.6 % | 33.6 % | 23.4 % |
| 4 MiB | `and` | `none` | 0.0 % | 27.2 % | 10.6 % | 6.2 % | 0.7 % | 44.7 % | 25.5 % |
| 4 MiB | `and` | `all` | 25.8 % | 0.0 % | 9.5 % | 5.9 % | 0.6 % | 41.7 % | 23.1 % |
| 8 MiB | `term` | `none` | 0.0 % | 7.9 % | 4.3 % | 2.9 % | 0.8 % | 15.9 % | 6.6 % |
| 8 MiB | `term` | `all` | 23.4 % | 0.0 % | 3.6 % | 2.8 % | 0.7 % | 30.5 % | 20.8 % |
| 8 MiB | `and` | `none` | 0.0 % | 19.5 % | 9.1 % | 6.8 % | 0.7 % | 36.1 % | 17.7 % |
| 8 MiB | `and` | `all` | 24.5 % | 0.0 % | 8.6 % | 5.9 % | 0.8 % | 39.9 % | 21.7 % |
| 16 MiB | `term` | `none` | 0.0 % | 0.6 % | 2.5 % | 2.0 % | 0.6 % | 5.7 % | 0.1 % |
| 16 MiB | `term` | `all` | 19.2 % | 0.0 % | 2.9 % | 2.0 % | 0.5 % | 24.7 % | 16.1 % |
| 16 MiB | `and` | `none` | 0.0 % | 5.8 % | 7.8 % | 4.4 % | 0.9 % | 18.9 % | 4.7 % |
| 16 MiB | `and` | `all` | 21.2 % | 0.0 % | 5.9 % | 5.3 % | 0.6 % | 33.1 % | 18.4 % |
| 32 MiB | `term` | `none` | 0.0 % | 0.2 % | 0.0 % | 0.4 % | 0.4 % | 0.9 % | 0.0 % |
| 32 MiB | `term` | `all` | 16.9 % | 0.0 % | 1.6 % | 1.4 % | 0.8 % | 20.7 % | 14.5 % |
| 32 MiB | `and` | `none` | 0.0 % | 1.0 % | 2.0 % | 1.0 % | 0.8 % | 4.9 % | 0.0 % |
| 32 MiB | `and` | `all` | 19.3 % | 0.0 % | 2.8 % | 3.0 % | 0.8 % | 25.9 % | 16.9 % |
| 64 MiB | `term` | `none` | 0.0 % | 0.6 % | 0.9 % | 0.6 % | 0.4 % | 2.5 % | 0.0 % |
| 64 MiB | `term` | `all` | 1.3 % | 0.0 % | 0.9 % | 0.3 % | 0.7 % | 3.2 % | 0.0 % |
| 64 MiB | `and` | `none` | 0.0 % | 0.2 % | 2.1 % | 1.1 % | 0.5 % | 3.8 % | 0.0 % |
| 64 MiB | `and` | `all` | 0.2 % | 0.0 % | 1.6 % | 1.0 % | 1.8 % | 4.5 % | 0.0 % |
| 128 MiB | `term` | `none` | 0.0 % | 1.1 % | 1.0 % | 0.8 % | 0.6 % | 3.5 % | 0.0 % |
| 128 MiB | `term` | `all` | 0.9 % | 0.0 % | 0.7 % | 0.3 % | 0.7 % | 2.5 % | 0.0 % |
| 128 MiB | `and` | `none` | 0.0 % | 0.2 % | 4.0 % | 0.9 % | 0.7 % | 5.8 % | 0.0 % |
| 128 MiB | `and` | `all` | 1.0 % | 0.0 % | 2.6 % | 1.5 % | 1.1 % | 6.1 % | 0.0 % |
| 256 MiB | `term` | `none` | 0.0 % | 0.8 % | 0.6 % | 0.7 % | 1.3 % | 3.4 % | 0.0 % |
| 256 MiB | `term` | `all` | 0.8 % | 0.0 % | 0.9 % | 0.4 % | 0.4 % | 2.4 % | 0.0 % |
| 256 MiB | `and` | `none` | 0.0 % | 0.7 % | 2.3 % | 1.2 % | 0.5 % | 4.8 % | 0.0 % |
| 256 MiB | `and` | `all` | 0.9 % | 0.0 % | 2.7 % | 0.7 % | 1.1 % | 5.3 % | 0.0 % |

What the table states: with `none` no `DocStore` row is decoded at any size (15.2.20 holds in the profile); what a
small cache decodes instead is the `IdList`'s blocks (its record ends and records: 46 % of the samples with no cache,
7.9 % at 8 MiB, 0.6 % at 16 MiB), then the postings and term-info blocks (4.3 % + 2.9 % for `term` and 9.1 % + 6.8 %
for `and` at 8 MiB), all gone by 32 MiB. With `all` the rows' blocks stay the largest decode up to 32 MiB (16.9 % /
19.3 %) and vanish at 64 MiB. Above the working set the decode share is the 2–6 % of a cache hit's lookup and
copy, and zstd is 0.0 %.

## 4. Hypotheses (not measured here)

- **A miss costs about 10 µs because a block is zstd-compressed and CRC-checked whole.** The slope of §2.2 item 3
  (11.4 / 10.0 µs per miss on `term`) is the decode of one 16 KiB block (SPEC §5.2: zstd per block, CRC32C over
  it) plus the lookup. Postings and frequency blocks are bit-packed already, so zstd gains little on them; a writer
  choosing `Compression::None` per section (SPEC §5.2 lets it choose per block) would make their misses cheaper
  without changing what is cached. Untested; a leaf of its own if 15.2.4 wants it.
- **A real workload's working set is larger than these 200 queries'.** The grid repeats one row's 200 queries, so
  its hit rates at a given size are an upper bound for that size; a mixed workload (every row at once, or a user's
  query stream) touches more blocks and would want more than 32 MiB to hit as often. The 500k tier would scale the
  working set with the index (not run here: its data is not pinned in this checkout).
- **The `IdList` is cheap to keep and costly to miss.** Its decoded size on this index is about 3 MB (200 000 record
  ends of 8 bytes, then the ids), so a cache a few MiB larger than the postings' and terms' working set keeps every
  id lookup a hit (the grid: 0.6 % of the samples at 16 MiB, 0 misses from 32 MiB). Below that, §2.2 item 7 holds:
  `none` is slower than the row path it replaced. The reading of the code: a record read on either path is two or
  three block reads (`store::record`, `crates/persia-engine/src/segment/read/store.rs`: the record's end and the one
  before it, 8 bytes each in the ends' block, which a cache of 0 decodes twice, then the record's bytes), so
  `identity` costs the `IdList`'s two or three reads plus the `BlobRefs`' (none on this index, which has no blob:
  the section is absent) where `document` costs the row's two or three; the counts match the grid's equal misses.
  Why an `IdList` miss costs more than a row miss is not measured: the candidates are the ids' blocks decoding
  slower than the rows' (zstd's share, §3) and the ends' block decoded twice per hit. One block read per id lookup
  (the ends kept decoded per open segment, 8 bytes a document, or the id and its end in one block), or the row path
  when the cache is below a threshold, would remove the regression on small caches: proposed as 15.2.26, not done
  here.
- **The pool overlaps `and`'s decodes.** `and`'s per-miss slope (6.1 / 5.3 µs) is lower than `term`'s because its
  lists run on the pool, where misses in different views overlap; the calling thread's own misses (`IdList`, term
  info at plan time) do not.

## 5. What the data suggests, as input to 15.2.4 (text only; no default changes here)

On a 200k-document, 82 MB index, a block cache of **32 MiB** holds the decoded working set of either row's 200
queries with `projection: "none"` (24–29 MB, §2.2 item 1) and **64 MiB** holds it with `projection: "all"` (44–47
MB): about half the index's size on disk, measured as decoded blocks. At those sizes the rows read `term` 0.12 ms
and `and` 0.10 ms at p50 (1.4x and 1.3x Tantivy's eligible row, context numbers), against 0.20 and 0.30 ms at the
8 MiB default (2.4x and 3.8x); the p99s read 3.4x and 1.9x, so the cache size alone does not close area 1's exit,
and it is the largest fixed cost left. If 15.2.4 reads the same on the 500k tier and on an eligible run, a default
in the 32–64 MiB range for an index of this size, or a rule tied to the index's size (the sum of its segments'
sections other than the store, or half the file), is what this grid points to; the cost is RSS (the cache is decoded
bytes: 64 MiB of RAM when full) and nothing at open (the cache grows as blocks are read). This is the measurement
15.2.4 asked for, not its decision: 15.2.4 sets the number with its own eligible evidence and a SPEC §10.6 / ADR
note.

## 6. Machine teardown

Pending at the time of this commit: the machine is still on governor `performance` with `kernel.perf_event_paranoid = 1`
(set before the root session, `docs/perf/2026-11-30-root-profile.md`); the owner runs the two restoring commands after
this batch's last measurement, and the read-back values are recorded here and in that document.
