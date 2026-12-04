# The block cache's lookups on the column paths (ROADMAP 15.2.40)

Status: measured 2026-12-04 on the 15.2.8 machine, internal, not publishable (BENCHMARKS.md §1, §12). Measured first
at `a0ae952` (ROADMAP 15.2.15, the column decode) on the base-shape 200k index (`profile-persia-t33-after`), as the
leaf asks; every number names its run and file under `docs/perf/data/2026-12-04-column-lookups/` (`count/`: the
counting build `scripts/instr40-h15.patch` over `a0ae952`, per warm query = (3 passes − 1 pass) / 400, r1 and r2
identical). The before/after shares and the eligible rows are in
`docs/benchmarks/compare-2026-12-04-200k-after-15.2.40.md`.

**In one paragraph.** After 15.2.15 the decode is no longer the column path's largest cost, the cache's lookups are:
a `sorted` query still looks the block cache up 1 099 times and a `facet` query 1 165, 3 times per FOR block a reader
enters (two lookups for its two ends, one for its bytes) and 3 more when the sort reads the block's bounds first.
Which could be one: the bounds and the keys of a block (the same block fetched twice), the two ends of a block (two
adjacent `u64`s, read one at a time), the ends of consecutive blocks (one table, a few hundred bytes, in one framed
block), consecutive FOR blocks of one framed block (12 to 30 to a block of 16 KiB), and a column open's header, counts
and ends (in one or two framed blocks). The change keeps the framed blocks a reader reads the ends and the bytes from,
and reads the bounds from the block it holds. The cache itself is unchanged: its order, byte bound and counters (SPEC
§10.6), and every test of it. A cache sharded by key is not needed: the lock is contended in 0.06–0.31 % of the rows'
cycles after it (§3).

## 1. Which lookups a column read makes, after 15.2.15 (`count/after15-*`)

| row, call site | FOR blocks fetched | lookups | of which block ends (`block_range`) | of which bytes |
|---|---|---|---|---|
| `sorted`, the key read | 170.56 | 516.81 | 335.94 | 180.87 |
| `sorted`, the bounds (`NumericKeys::block`) | 160.25 | 488.45 | 317.95 | 170.50 |
| `sorted`, the column's open | — | 36.00 | 12.00 | — |
| `facet`, the keyword column's open | 11.63 | 98.86 (5.82 the dictionary) | 40.70 | — |
| `facet`, the starts | 166.80 | 505.40 | 328.55 | 176.85 |
| `facet`, the ords | 166.78 | 502.07 | 328.50 | 173.57 |
| postings, terms and norms | | 57.9 / 58.1 | | |

Whole-block decodes after 15.2.15, for the record of that leaf: `sorted` 17.68 per query (170.56 before), `facet`
94.83 (345.2 before: starts 66.43, ords 28.40, the open none); values read alone 2 081.9 and 4 155.6.

The bounds' 160.25 fetches per `sorted` query find nothing to skip on this corpus: `popularity` is in 0..=998 and a
block's upper bound is its minimum plus `2^width − 1`, so with width 10 no block ranks after the kept hits (15.2.14's
range review); the bound read is kept (SPEC §7.4 skips the blocks that lose, ROADMAP 7.5.6) but costs no fetch of
its own now.

## 2. The change

- **One fetch for a block's bounds and its keys.** `NumericKeys::block` (and `NumericColumn::select`) take a block's
  bounds from the header of the block the reader then holds (`ForBuf::bounds`), so the key reads that follow use it.
- **Both ends of a block in one read**, through the framed block that held the last ends read (`ForBuf::ends`,
  `ForColumn::block_range_held`): along a column, the ends cost a lookup when they move to another framed block.
- **The bytes of a FOR block through the framed block that held the last one** (`Stream::hold` with a held block): a
  lookup when the FOR block lies in another framed block; one that spans two is still copied through the cache.
- **A column's open** reads its header, counts and ends through one held block (`Parts`), and the keyword column's two
  starts through it.

The order the cache keeps is still least-recently-used over its lookups: a framed block a reader holds is looked up
once when the reader enters it, not again for each FOR block in it, as the postings and norms cursors already did
(SPEC §10.6: "a reader keeps the block it is reading in each stream it reads"). The counters count the same events
(a hit is a read the cache served), so there are fewer of them.

## 3. Contention

After the change (`count/after40-*`, r1 and r2 identical): **107.75 lookups per `sorted` query and 151.40 per `facet`
query**, against 1 099.1 and 1 164.5; `sorted` fetches each FOR block once (14.64 by the key reads, 155.91 by the
bounds, 170.55 together against 330.8), the opens 6.00 (`sorted`, 36.00 before) and 17.57 (`facet`, 98.86 before). In
the records of the quiet session (`compare-2026-12-04-200k-after-15.2.40.md`, last table): the block cache and its
lock 2.36 / 2.90 % of `sorted`'s cycles (self; 8.49 / 10.86 % at the base, 12.55 / 16.17 % after 15.2.15) and 1.27 /
1.80 % of `facet`'s; the lock contended in 0.06 / 0.31 % and 0.12 / 0.15 % (inclusive; 1.1–4.9 % at the base). The
lock no longer shows: a cache sharded by key is not opened.
