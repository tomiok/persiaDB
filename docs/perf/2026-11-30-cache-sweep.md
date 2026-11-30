# Finding: block cache hit rate against capacity at the 200k tier (ROADMAP 15.2.21)

Status: measurement only, 2026-11-30. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12). Every
number names its run or file; nothing here is a product claim, and **nothing here changes a default**: the block
cache's default stays 8 MiB (`BlockCache::DEFAULT_CAPACITY`, SPEC §10.6), and the size this data suggests is
written in §5 as text, as input to ROADMAP 15.2.4, which decides with its own eligible evidence and a SPEC/ADR note.
Appended 2026-11-30, after 15.2.4 set the default to 64 MiB from §5 (ADR-0070): §7, the same grid on the 500k tier
(ROADMAP 15.2.25), which reads that choice at the decision tier and is why 15.2.4 was revised to a rule.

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

## 7. The grid on the 500k tier (ROADMAP 15.2.25)

Status: measurement, 2026-11-30, appended after 15.2.4 set the default to 64 MiB (ADR-0070) from §5; this section is
the 500k reading of that choice. Internal, single desktop, not publishable. Every number names its file under
`/tmp/persia-wave8/sweep500/` on the 15.2.8 machine (kept uncommitted, as §1's) and head `aa2c494` (the 15.2.4
commit, tree clean of source changes: the three dirty paths were this finding, the ROADMAP and `docs/benchmarks.md`).

### 7.1 Facts: what was run

- **Data**: the 500k tier as pinned (`datasets/checksums/500k.sha256`: `corpus.jsonl`, `relevance.jsonl` and
  `queries-1.jsonl` verified `OK` with `sha256sum -c` before the index was built; the data was already present
  under the checkout's `data/` from `just compare-data`, so nothing was downloaded again).
- **Index**: `benches/compare/data/work/profile-persia-500k/bench.persia`, built by `adapter-persia trial` with
  `correctness_only: true` from a config like the 200k profile index's (`/tmp/persia-wave8/profile-500k.config.json`:
  the 500k corpus, batches of 10 000, no `target_segments`, the persia CLI of this checkout), correctness pass
  green, **193 332 888 bytes, 8 segments** (five of 80 000 documents, the rest smaller) once settled: see 7.2.
- **Command**: `/tmp/persia-wave8/sweep500.sh`, `sweep.sh` of §1 with the 500k paths and one more size:
  `adapter-persia profile --dir data/work/profile-persia-500k --queries data/msmarco/500k/queries-1.jsonl --kinds
  <row> --passes 20 --warmup-passes 2 --options '{"block_cache_bytes": <size>, "projection": "<projection>"}'`
  for every size in 0, 1, 4, 8, 16, 32, 64 (the default since 15.2.4), 128, 256, 512 MiB (above the index's 184
  MiB on disk), row in `term`, `and`, projection in `none`, `all`, two repetitions of the whole grid (80 runs,
  each a new process and a fresh cache, 2 warm-up passes then 20 timed passes over the row's 200 queries), then
  `perf record -F 2000 -g -D 700` of the frame-pointer build (`target-fp/`, built as §3's) per cell. The
  latencies are context, never a measured row; hits and misses are `Db::block_cache_stats` per timed query.
- **Machine**: as §1 (AMD Ryzen 5 3600, governor `performance` on every CPU, `perf_event_paranoid` 1,
  `kptr_restrict` 1, all read back at the start and not changed). Start 14:51:36, grid end 14:54:30, perf records
  end 14:56:05 (−03:00). 1-minute load 0.96 at the start (the desktop's own processes, a browser tab among them,
  were using about 0.3–0.6 cores all afternoon: the eligible run of 15.2.4 had to wait for them) and 2.2–3.0
  during the grid (the sweep's own `and` rows keep several cores busy); `k10temp` Tctl 66 °C at the start, 79 °C at
  the end, under the harness's 90 °C limit. Not a `compare run`: no eligibility block exists for it (§1's last
  bullet).

### 7.2 A first grid was discarded: the index settled under it

The first run of the grid (14:44:42–14:49:38, kept as `/tmp/persia-wave8/sweep500-unsettled/`, 121 outputs) is not
a measurement and is not read here. The trial's close had left the 500k index at 294 557 712 bytes with merges
pending, and the grid's first read-write opens ran them and the automatic compaction (SPEC §4.6) in the background:
the file was rewritten to 193 332 888 bytes at 14:46, a minute into repetition 1. Its rows show it: the two
repetitions disagreed by 20–40 % at p50 and in misses per query at every size under the working set (`term/none`
at 8 MiB 56 against 36.1 misses per query), the block reads per query varied with the cache size (225 at 0, 611 at
1 MiB, 114 at 64 MiB: the merges' and the compaction's reads of the input segments went through the same cache and
were counted beside the queries'), and the entries at 64 MiB differed between repetitions (3 459 against 2 874
blocks: fewer segments after the merges). After it, one more `profile` run left the file byte-identical (SHA-256
`1374fb0df7044504…` before and after) and reproduced repetition 2 (p50 0.136 ms, 396 112 hits), so the index was
settled, and the grid below was run again from the start. Two things to keep: a profile index must be opened once
and left to settle before a grid (the 200k index of §1 had been, by the root session's runs), and a sweep's reads
per query must be checked to be the same at every size (they are below: 90 for `term`, 108 for `and`), which is
how an index changing under the sweep shows.

### 7.3 Facts: the grid (rep 1 / rep 2; misses and hits per timed query; hit rate over the timed passes)

### `term`, projection `none`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.859 / 0.864 | 1.259 / 1.268 | 90.3 / 90.3 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.757 / 0.756 | 1.166 / 1.166 | 74.3 / 74.4 | 16 | 17.8 % | 65, 1040672 |
| 4 MiB | 0.643 / 0.645 | 1.101 / 1.117 | 43.5 / 43.5 | 47 | 51.8 % | 258, 4190423 |
| 8 MiB | 0.534 / 0.541 | 0.92 / 0.941 | 36.1 / 36.1 | 54 | 60 % | 514, 8384727 |
| 16 MiB | 0.354 / 0.361 | 0.711 / 0.737 | 25.4 / 25.4 | 65 | 71.9 % | 1036, 16766935 |
| 32 MiB | 0.186 / 0.186 | 0.58 / 0.583 | 11.2 / 11.2 | 79 | 87.6 % | 2061, 33546700 |
| 64 MiB | 0.139 / 0.141 | 0.575 / 0.566 | 0 / 0 | 90 | 100 % | 2874, 46829799 |
| 128 MiB | 0.14 / 0.144 | 0.565 / 0.582 | 0 / 0 | 90 | 100 % | 2874, 46829799 |
| 256 MiB | 0.14 / 0.141 | 0.57 / 0.568 | 0 / 0 | 90 | 100 % | 2874, 46829799 |
| 512 MiB | 0.139 / 0.139 | 0.567 / 0.573 | 0 / 0 | 90 | 100 % | 2874, 46829799 |

### `term`, projection `all`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.778 / 0.787 | 1.183 / 1.192 | 90.5 / 90.5 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.696 / 0.693 | 1.104 / 1.098 | 74.9 / 74.9 | 16 | 17.3 % | 65, 1040672 |
| 4 MiB | 0.622 / 0.631 | 1.044 / 1.068 | 45.6 / 45.6 | 45 | 49.6 % | 257, 4186400 |
| 8 MiB | 0.596 / 0.602 | 0.96 / 0.954 | 40.5 / 40.5 | 50 | 55.2 % | 513, 8380704 |
| 16 MiB | 0.542 / 0.539 | 0.942 / 0.934 | 33.4 / 33.4 | 57 | 63.1 % | 1034, 16769206 |
| 32 MiB | 0.453 / 0.457 | 0.823 / 0.833 | 23.3 / 23.3 | 67 | 74.2 % | 2058, 33546422 |
| 64 MiB | 0.379 / 0.38 | 0.852 / 0.855 | 12.8 / 12.8 | 78 | 85.8 % | 4106, 67098239 |
| 128 MiB | 0.154 / 0.146 | 0.705 / 0.593 | 0 / 0 | 90 | 100 % | 4326, 70702719 |
| 256 MiB | 0.146 / 0.149 | 0.605 / 0.628 | 0 / 0 | 90 | 100 % | 4326, 70702719 |
| 512 MiB | 0.149 / 0.146 | 0.601 / 0.589 | 0 / 0 | 91 | 100 % | 4326, 70702719 |

### `and`, projection `none`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.79 / 0.797 | 1.123 / 1.141 | 108.5 / 108.5 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.694 / 0.699 | 1.053 / 1.064 | 84.8 / 84.8 | 24 | 21.9 % | 64, 1038352 |
| 4 MiB | 0.651 / 0.649 | 1.043 / 1.027 | 68.4 / 68.4 | 40 | 37 % | 257, 4186400 |
| 8 MiB | 0.62 / 0.627 | 0.987 / 1.009 | 58.9 / 58.9 | 50 | 45.7 % | 514, 8388245 |
| 16 MiB | 0.507 / 0.512 | 0.889 / 0.909 | 46.3 / 46.3 | 62 | 57.3 % | 1027, 16772088 |
| 32 MiB | 0.307 / 0.308 | 0.746 / 0.753 | 25.3 / 25.3 | 83 | 76.7 % | 2052, 33553322 |
| 64 MiB | 0.15 / 0.147 | 0.596 / 0.584 | 0 / 0 | 108 | 100 % | 3739, 61014320 |
| 128 MiB | 0.145 / 0.149 | 0.567 / 0.602 | 0 / 0 | 108 | 100 % | 3739, 61014320 |
| 256 MiB | 0.148 / 0.149 | 0.573 / 0.601 | 0 / 0 | 108 | 100 % | 3739, 61014320 |
| 512 MiB | 0.148 / 0.149 | 0.597 / 0.593 | 0 / 0 | 108 | 100 % | 3739, 61014320 |

### `and`, projection `all`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 0 | 0.742 / 0.747 | 1.05 / 1.098 | 108.6 / 108.6 | 0 | 0 % | 0, 0 |
| 1 MiB | 0.635 / 0.641 | 0.987 / 1.026 | 85.1 / 85.1 | 24 | 21.7 % | 64, 1038352 |
| 4 MiB | 0.635 / 0.637 | 1.03 / 0.978 | 69.1 / 69.1 | 39 | 36.3 % | 257, 4186400 |
| 8 MiB | 0.625 / 0.632 | 0.976 / 0.981 | 60.3 / 60.4 | 48 | 44.4 % | 513, 8380704 |
| 16 MiB | 0.588 / 0.59 | 0.963 / 0.953 | 49.2 / 49.2 | 59 | 54.7 % | 1026, 16764547 |
| 32 MiB | 0.483 / 0.485 | 0.877 / 0.901 | 32.3 / 32.3 | 76 | 70.2 % | 2050, 33541763 |
| 64 MiB | 0.381 / 0.377 | 0.949 / 0.953 | 13 / 13 | 96 | 88.1 % | 4098, 67096195 |
| 128 MiB | 0.153 / 0.151 | 0.62 / 0.632 | 0 / 0 | 109 | 100 % | 4716, 77095094 |
| 256 MiB | 0.154 / 0.151 | 0.64 / 0.636 | 0 / 0 | 109 | 100 % | 4716, 77095094 |
| 512 MiB | 0.153 / 0.153 | 0.633 / 0.624 | 0 / 0 | 109 | 100 % | 4716, 77095094 |

Reading the columns as in §2. The reads per query (hits plus misses) are the same at every size and in both
repetitions: 90 (`term`, `none`), 90–91 (`term`, `all`), 108 (`and`, `none`), 109 (`and`, `all`); the one block
more with `all` is the row's.

### 7.4 What reproduces

Every p50 of the grid repeats within 0.009 ms between the two repetitions (the largest gaps: `term/all` at 4 MiB,
0.622 against 0.631, and at 0, 0.778 against 0.787; `term/all` at 128 MiB, 0.154 against 0.146; every other cell
within 0.007), every p99 within 0.052 ms but one (`term/all` at 128 MiB, 0.705 against 0.593; the next, `and/all`
at 4 MiB, 1.030 against 0.978, and at 0, 1.050 against 1.098), and the misses per query are identical to the first
decimal in 37 of the 40 cells and within 0.2 in the other three (`term/none` and `term/all` at 1 MiB, `and/all` at
8 MiB). The index is byte-identical before and after the grid (SHA-256 `1374fb0df7044504…`, 7.2).

### 7.5 Facts the grid states, read against §2 (the 200k tier)

1. **The working set scales with the index, as §4's hypothesis says.** The decoded working set of a row's 200
   queries, read as the cache's bytes once the misses are 0: `term/none` 46.8 MB (2 874 blocks; 23.9 MB at 200k,
   ×1.96), `and/none` 61.0 MB (3 739; 29.0 MB, ×2.10), `term/all` 70.7 MB (4 326; 46.7 MB, ×1.51), `and/all` 77.1
   MB (4 716; 44.4 MB, ×1.74). The index on disk went 81.7 → 193.3 MB (×2.37, with 8 segments against 6). So the
   `none` working set is 0.24–0.36 of the file at either tier and the `all` working set 0.37–0.57 of it; as a share
   of the file, both fall from 200k to 500k, `all`'s the more (the page's rows are 10 per query whatever the tier, and a
   term's postings grow with `df`, not with the row count).
2. **At the 64 MiB default the harness's rows are cached, the default projection's are not.** `term/none` and
   `and/none` read 0 misses per query from 64 MiB (p50 0.139 / 0.141 and 0.150 / 0.147 ms; 128–512 MiB add
   nothing), as at 200k from 32 MiB. With `all`, 64 MiB misses 12.8 (`term`) / 13.0 (`and`) blocks per query, the
   rows' blocks (7.7's owners: 11.6 % / 12.8 % of the samples in the record arrays at 64 MiB, zstd 9.6 % / 10.8 %),
   and the rows read 0.379 / 0.381 ms at p50 against 0.146–0.154 once cached at 128 MiB: 2.5x. At 8 MiB, the
   default before 15.2.4, every cell still missed 36–60 blocks per query.
3. **The cost per miss** (the slope from 0 to the cached size, as §2.2 item 3): `term/none` (0.859 − 0.139) / 90.3 =
   **8.0 µs per miss**, `term/all` 7.0, `and/none` 5.9, `and/all` 5.4: the same order as at 200k (11.4 / 10.0 /
   6.1 / 5.3), a little lower on `term` (its views run on the pool at this tier more often: the queries' `df`s are
   2.5x larger, so more of them pass the calling-thread threshold and their misses overlap).
4. **The cached rows against Tantivy**: no eligible 500k row exists in this batch (15.2.8's note), so no ratio is
   read here.

### 7.6 Does 15.2.4's choice hold at 500k? The rule's cells

It holds for the harness's shape (`projection: "none"`: 0 misses from 64 MiB, item 2) and **does not hold for the
default projection** (`all`: 13 misses per query at 64 MiB, the row path 2.5x slower than cached). ADR-0070 chose 64
over 32 MiB precisely so that the default projection's rows are cached beside the postings; at the decision tier a
fixed 64 MiB no longer does that, and item 1 says the working set keeps growing with the index. So 15.2.4 is
revised (its own commit, after this one): the default is **half the container's length at the open, at least
64 MiB** (`block_cache_bytes` unset; a set size is taken as it is), which is 64 MiB on the 200k index (81.7 MB /
2 < 64 MiB: the eligible run of 15.2.4 ran at exactly the rule's value there) and 96 666 444 bytes (92.19 MiB) on
this one. The rule's value on this index, run as four more cells of the grid (`sweep500-rule.sh`, two
repetitions, 14:57:26–14:57:35, load 0.95 at the start):


### `term`, projection `none`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 92.1883 MiB | 0.139 / 0.137 | 0.558 / 0.56 | 0 / 0 | 90 | 100 % | 2874, 46829799 |

### `term`, projection `all`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 92.1883 MiB | 0.144 / 0.144 | 0.607 / 0.59 | 0 / 0 | 91 | 100 % | 4326, 70702719 |

### `and`, projection `none`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 92.1883 MiB | 0.15 / 0.152 | 0.588 / 0.615 | 0 / 0 | 108 | 100 % | 3739, 61014320 |

### `and`, projection `all`

| cache | p50 ms (rep 1 / rep 2) | p99 ms (rep 1 / rep 2) | misses per query (rep 1 / rep 2) | hits per query | hit rate | entries, bytes at the end (rep 1) |
|---|---|---|---|---|---|---|
| 92.1883 MiB | 0.157 / 0.152 | 0.69 / 0.636 | 0 / 0 | 109 | 100 % | 4716, 77095094 |

Every cell reads 0 misses per query, the cache holding the `all` working set (70.7 / 77.1 MB) under the 92.19 MiB,
and the rows read as at 128 MiB (`term/all` 0.144 / 0.144 ms, `and/all` 0.157 / 0.152 at p50). Half the file
leaves a margin over the largest working set at both tiers (0.57 of the file at 200k with `all`, 0.40 here), and
the margin is what a mixed query stream, wider than one row's 200 queries, would use (§4's second hypothesis, still
not measured). The cost is memory in proportion to the index, bounded, never reserved; ADR-0070's amendment and SPEC
§10.6 say what that means and when to set a size instead. The rule has no ceiling: the two tiers here are 82 and
193 MB, and whether the working-set share holds on a container of several GB, where half the length is a cache of
GBs per `Db`, is not measured; a cap, if any, is ROADMAP 15.2.28's, decided on a grid there (ADR-0070 amendment
item 5).

### 7.7 Facts: where the decodes go at each size (`perf record` of the frame-pointer build, one run per cell)

As §3, with the same script (`sweep-perf.sh` over `sweep500/`): the share of all CPU samples of the process whose
stack holds a `BlockCache::get_item` miss decoding a block of that owner, and the share inside zstd. One column
differs from §3's table: `record arrays` is `store::record`, the `DocStore` row with `all` and the `IdList` record
with `none` (both read through the record-array reader of SPEC §5.3.6; §3 split them by the caller, `document`
against `id_of`). The records are short (0.5–1.2 s of timed passes, 966–2 305 samples each), so a share is coarse
to about ±2 points; the direction per size is what to read.

| cache | row | projection | samples | record arrays | postings | terms | columns/norms | all decodes (get_item) | zstd |
|---|---|---|---|---|---|---|---|---|---|
| 0 | `term` | `none` | 1376 | 34.0 % | 2.4 % | 1.2 % | 2.1 % | 39.7 % | 33.3 % |
| 0 | `term` | `all` | 1433 | 30.1 % | 2.7 % | 1.3 % | 2.2 % | 36.3 % | 28.8 % |
| 0 | `and` | `none` | 1505 | 28.7 % | 6.2 % | 3.2 % | 2.8 % | 40.9 % | 27.8 % |
| 0 | `and` | `all` | 1511 | 26.2 % | 5.9 % | 3.3 % | 3.4 % | 38.8 % | 25.0 % |
| 1 MiB | `term` | `none` | 2305 | 24.0 % | 6.7 % | 2.9 % | 5.2 % | 38.8 % | 22.5 % |
| 1 MiB | `term` | `all` | 2298 | 20.8 % | 6.4 % | 2.8 % | 5.2 % | 35.2 % | 19.0 % |
| 1 MiB | `and` | `none` | 2256 | 19.3 % | 12.9 % | 6.1 % | 3.9 % | 42.2 % | 18.1 % |
| 1 MiB | `and` | `all` | 2178 | 16.6 % | 13.5 % | 6.6 % | 4.0 % | 40.8 % | 15.2 % |
| 4 MiB | `term` | `none` | 2038 | 22.4 % | 6.4 % | 3.0 % | 1.4 % | 33.1 % | 20.9 % |
| 4 MiB | `term` | `all` | 2060 | 20.9 % | 7.0 % | 3.2 % | 1.4 % | 32.5 % | 18.8 % |
| 4 MiB | `and` | `none` | 2250 | 18.7 % | 13.2 % | 6.7 % | 2.1 % | 40.7 % | 17.4 % |
| 4 MiB | `and` | `all` | 2177 | 16.7 % | 14.0 % | 7.3 % | 1.8 % | 39.7 % | 14.9 % |
| 8 MiB | `term` | `none` | 2007 | 18.4 % | 6.5 % | 3.1 % | 1.3 % | 29.2 % | 16.7 % |
| 8 MiB | `term` | `all` | 2012 | 19.3 % | 6.7 % | 3.0 % | 1.3 % | 30.4 % | 16.9 % |
| 8 MiB | `and` | `none` | 2140 | 17.8 % | 13.0 % | 6.8 % | 1.8 % | 39.4 % | 16.2 % |
| 8 MiB | `and` | `all` | 2104 | 16.5 % | 13.3 % | 6.8 % | 1.4 % | 38.0 % | 14.5 % |
| 16 MiB | `term` | `none` | 1871 | 10.3 % | 7.0 % | 3.8 % | 1.6 % | 22.7 % | 8.9 % |
| 16 MiB | `term` | `all` | 2014 | 16.9 % | 5.9 % | 3.3 % | 1.4 % | 27.4 % | 14.3 % |
| 16 MiB | `and` | `none` | 2124 | 14.6 % | 12.2 % | 7.3 % | 1.6 % | 35.7 % | 13.2 % |
| 16 MiB | `and` | `all` | 2141 | 16.1 % | 12.3 % | 7.0 % | 1.5 % | 36.8 % | 13.8 % |
| 32 MiB | `term` | `none` | 1464 | 1.6 % | 4.6 % | 3.0 % | 1.6 % | 10.8 % | 1.0 % |
| 32 MiB | `term` | `all` | 1884 | 14.0 % | 4.4 % | 2.4 % | 1.6 % | 22.4 % | 11.9 % |
| 32 MiB | `and` | `none` | 1829 | 9.1 % | 9.0 % | 6.5 % | 1.5 % | 26.0 % | 7.9 % |
| 32 MiB | `and` | `all` | 1930 | 14.1 % | 8.5 % | 5.7 % | 1.8 % | 30.0 % | 11.9 % |
| 64 MiB | `term` | `none` | 966 | 0.5 % | 1.5 % | 0.6 % | 1.2 % | 3.9 % | 0.0 % |
| 64 MiB | `term` | `all` | 1525 | 11.6 % | 2.2 % | 1.7 % | 1.2 % | 16.8 % | 9.6 % |
| 64 MiB | `and` | `none` | 1135 | 0.6 % | 3.3 % | 1.7 % | 1.9 % | 7.5 % | 0.0 % |
| 64 MiB | `and` | `all` | 1582 | 12.8 % | 4.1 % | 3.2 % | 1.6 % | 21.8 % | 10.8 % |
| 128 MiB | `term` | `none` | 1024 | 0.6 % | 1.8 % | 0.7 % | 1.6 % | 4.7 % | 0.0 % |
| 128 MiB | `term` | `all` | 1132 | 0.6 % | 1.7 % | 0.6 % | 1.4 % | 4.3 % | 0.0 % |
| 128 MiB | `and` | `none` | 1083 | 0.5 % | 3.1 % | 1.9 % | 1.9 % | 7.3 % | 0.0 % |
| 128 MiB | `and` | `all` | 1245 | 0.5 % | 4.0 % | 1.7 % | 1.7 % | 7.9 % | 0.0 % |
| 256 MiB | `term` | `none` | 988 | 0.6 % | 1.6 % | 0.9 % | 1.2 % | 4.2 % | 0.0 % |
| 256 MiB | `term` | `all` | 1059 | 0.7 % | 1.3 % | 0.4 % | 1.1 % | 3.5 % | 0.0 % |
| 256 MiB | `and` | `none` | 1208 | 0.5 % | 3.7 % | 1.5 % | 1.7 % | 7.4 % | 0.0 % |
| 256 MiB | `and` | `all` | 1211 | 0.4 % | 3.5 % | 1.8 % | 1.5 % | 7.3 % | 0.0 % |
| 512 MiB | `term` | `none` | 1063 | 0.6 % | 1.7 % | 0.6 % | 1.4 % | 4.2 % | 0.0 % |
| 512 MiB | `term` | `all` | 1076 | 0.7 % | 1.6 % | 0.6 % | 1.5 % | 4.3 % | 0.0 % |
| 512 MiB | `and` | `none` | 1125 | 0.7 % | 3.7 % | 1.7 % | 1.4 % | 7.5 % | 0.0 % |
| 512 MiB | `and` | `all` | 1223 | 0.5 % | 3.6 % | 2.0 % | 1.8 % | 7.9 % | 0.0 % |

What the table states, as §3 did: with `none` the record arrays (here the `IdList`) are the largest decode up to
16 MiB and gone by 32 MiB (`term` 1.6 %, `and` 9.1 % there, 0.5–0.6 % at 64 MiB); with `all` the rows' blocks stay
the largest decode through 64 MiB (11.6 % / 12.8 %, zstd 9.6 % / 10.8 %) and vanish at 128 MiB, which is item 2 of
7.5 in samples. The postings and term-info decodes of `and` (13 % + 7 % at 1–8 MiB) fall to 3–4 % + 2 % by 64 MiB;
what is left above the working set is the 4–8 % of a cache hit's lookup and copy, and zstd reads 0.0 %. Item 7 of
§2.2 (`none` slower than `all` on a cache under 4 MiB) holds here too, at every size under the working set: at 0,
`term` 0.859 against 0.778 ms and `and` 0.790 against 0.742; at 8 MiB `term/none` is already the faster (0.534
against 0.596) but `and/none` is not until 16 MiB (0.620 against 0.625, then 0.507 against 0.588). 15.2.26
measures which read costs the extra.
