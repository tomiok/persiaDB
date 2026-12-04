# The column decode: whole FOR blocks for a few values (ROADMAP 15.2.15)

Status: measured 2026-12-04 on the 15.2.8 machine, internal, not publishable (BENCHMARKS.md §1, §12). Every number
names its run, record or bench and its file under `docs/perf/data/2026-12-04-column-decode/` (`README.md` names
each file). What a row costs before the change is measured at `9702683` (origin/main, #162) on the base-shape 200k
index (`profile-persia-t33-after`, 84 250 720 bytes, checked before every run); the change's choice comes from three
sweeps of scratch builds (context, never committed). The eligible before/after rows are in
`docs/benchmarks/compare-2026-12-04-200k-after-15.2.40.md`.

**In one paragraph.** 15.2.14's finding still shows at `9702683`: the column decode is 38.6 / 38.8 % of `sorted`'s
cycles and 46.5 / 48.0 % of `facet`'s (self time; 15.2.14 read 40.9–41.7 % and 49.7–49.9 % at `a7ed4c2`, the same
symbols, `unpack` 4 points lower), and per warm query `sorted` decodes 170.6 blocks of 1 024 values for 3 326 key
reads, `facet` 345.2 (166.8 of its starts, 166.8 of its ords and 11.6 at the keyword column's open, which reads one
value of each of two blocks and decodes both whole). A reader now keeps the block it reads (the framed block from the
cache, or a copy of a FOR block that spans two) and its checked header (`ForHeader`, new in `persia-format`), reads a
value alone from it, and decodes the block whole only once its reads turn dense: past 8 reads, closer together than 16
positions on average. The open reads its two values alone. Of the three candidates the leaf named, reading single values
won on every row; decoding a block once per view is what the code already did (and across queries it would keep 8 KiB
per block beside the framed bytes, a cache change SPEC §10.6 does not describe); decoding only the run a reader needs
is a single read for these readers, which ask for one value or a run of one to three.


## 1. Which reads decode whole blocks, before (`count/`)

The counting build (`scripts/instr40.patch` over `9702683`, `adapter-persia-instr-base`): per call site, FOR block
fetches (`with_block`), header bounds, whole-block decodes (`ForBuf`'s and `ForColumn::get`'s memo), values read,
block-cache lookups, and how many values each decoded `ForBuf` block served. Per warm query = (3 passes − 1 pass) /
400, r1 and r2 identical (`count/before-<row>-p<passes>-r<run>.log`).

| row, call site | blocks fetched | whole decodes | values read | values per decode | cache lookups |
|---|---|---|---|---|---|
| `sorted`, the sort's key read (`NumericKeys::key`) | 170.56 | 170.56 | 3 326.09 | 19.5 | 516.81 |
| `sorted`, the block's bounds (`NumericKeys::block`) | 160.25 | 0 | — | — | 488.45 |
| `sorted`, the column's open | — | 0 | — | — | 36.00 |
| `facet`, the keyword column's open (`KeywordColumn::read`) | 11.63 | 11.63 | 11.63 | 1 | 98.86 |
| `facet`, the starts (two per document) | 166.80 | 166.80 | 9 206.97 | 55.2 | 505.40 |
| `facet`, the ords | 166.78 | 166.78 | 4 603.48 | 27.6 | 502.07 |
| the postings, terms and norms (both rows) | | | | | 57.9–58.1 |

Totals: 1 099.1 lookups and 170.6 decodes per `sorted` query, 1 164.5 and 345.2 per `facet` query, as 15.2.14 counted.
How many values a decoded block served (the read that loads a block counts to the block before it, so each bucket is
one value early): `sorted` 160 of its 170.6 blocks served 64 or fewer, 10.5 between 65 and 256; `facet`'s starts 40.8
of 166.8 served more than 64, its ords 20.2.

## 2. The decode's share, before (`perf/before-*`)

Two records of each row, `cycles:u`, 100 passes: self time grouped by `scripts/classify14.awk` (15.2.14's), and the
frame-pointer records folded by `scripts/incl40.sh` (15.2.14's `incl14b.sh` with the cache's and the column read's
functions added).

| | `sorted` r1 / r2 | `facet` r1 / r2 |
|---|---|---|
| column FOR decode (self) | 38.55 / 38.82 % | 46.50 / 47.98 % |
| column block read (self) | 8.12 / 7.42 % | 9.72 / 9.23 % |
| block cache + lock (self) | 10.13 / 9.28 % | 6.65 / 4.81 % |
| `ForBlock::decode_into` (inclusive) | 40.07 / 39.95 % | 41.68 / 41.04 % |
| `BlockCache::get_item` (inclusive) | 11.09 / 11.53 % | 6.14 / 7.33 % |

The records ran while read-only agents of this session were working (1-minute load 2.2–2.7, `machine-state.log`):
per-process shares, context for the counts above. The before/after pair in the compare report's session is what
the leaf's [T] reads.

## 3. The candidates

- **Read single values** (`ForBlock::get`, which no search reader used). The `for_block` bench at `9702683`
  (`bench/blocks-before.log`): a block decoded whole 1.36–1.43 µs at widths 7–63 (0.30 µs at 64), a value read alone
  3.9–4.2 ns. At 20–55 values per block, reading them alone is 5–20 times cheaper than the decode. It needs the
  block's bytes and checked header kept between reads: `ForBlock` borrows its bytes, and reading a block again
  checks it again, which for a 64-bit block near the top of the key range unpacks it whole (`max_raw`). So
  `persia-format` gains `ForHeader` (`ForBlock::header`, `ForHeader::block`: the block over the bytes it was read
  from, checked for its length only), and a reader keeps the framed block that holds its FOR block (an `Arc` from the
  cache, as the norms and postings cursors do) or a copy of one that spans two.
- **Decode a block once per view and read keys from it**: what `ForBuf` did (ROADMAP 5.3.16), once per view per query.
  Keeping decoded blocks across queries would mean a decoded FOR block (8 KiB) beside its framed bytes in the cache,
  an entry SPEC §10.6 does not describe, and still a lookup per block; the single reads remove the decode instead.
- **Decode only the run a reader needs**: the sort reads one key per match, the facet two starts and a run of one to
  three ords per document; for them the run is a single read. A scan reads every value, which the decode serves.

## 4. When to decode: three sweeps (context; `sweep/`, `sweep2/`, `sweep3/`, `perq/`)

Scratch builds of the change with the rule's numbers from the environment (`scripts/sweep.patch`, `sweep2.patch`),
the warm profile of both rows (20 passes, 4 000 queries) and the `segment_columns` benches, each configuration twice
(forward, then reverse).

A fixed count of single reads per block (`sweep/`, before the rule): from 16 reads on, `sorted` p50 0.209–0.217 ms
(0.418 / 0.434 at 0, every value decoded); `facet` p50 0.275–0.423 against 0.629 / 0.636; but the dense cursors pay
the single reads of each block's first values (`numeric_key_cursor` 208 µs at 0, 254 at 64, 377 at 256), and
`facet` p99 rose to 1.74–2.00 ms against 1.66 / 1.71 (the base 1.58 / 1.60, `prof/before-facet-warm-r*.json`).

So the rule decides by density: the first `SAMPLE_READS` values alone, then decode once the reads are closer together
than `SPARSE_GAP` positions on average (`sweep2/`, `sweep3/`; p50 / p99 in ms, means in µs for the benches):

| sample, gap | `sorted` p50 | `sorted` p99 | `facet` p50 | `facet` p99 | `numeric_key_cursor` | sparse `keyword_ords` |
|---|---|---|---|---|---|---|
| always decode (control) | 0.438 / 0.408 | 0.845 / 0.829 | 0.637 / 0.641 | 1.616 / 1.608 | 205 / 192 | 166 / 168 |
| fixed 64 reads | 0.212 / 0.217 | 0.885 / 0.926 | 0.342 / 0.341 | 1.900 / 1.902 | 254 / 252 | 76 / 76 |
| 8, 4 | 0.210 / 0.214 | 0.796 / 0.850 | 0.329 / 0.311 | 1.815 / 1.833 | 213 / 240 | 78 / 77 |
| 8, 8 (`sweep3/`) | 0.215 / 0.215 | 0.844 / 0.871 | 0.314 / 0.334 | 1.646 / 1.703 | — | — |
| 8, 16 (`sweep3/`) | 0.215 / 0.217 | 0.834 / 0.837 | 0.364 / 0.350 | 1.631 / 1.628 | — | — |
| 8, 32 (`sweep3/`) | 0.220 / 0.219 | 0.871 / 0.813 | 0.416 / 0.373 | 1.644 / 1.754 | — | — |

The `facet` rows' p99 is its heaviest queries ("from", "your", "which": `perq/perq.txt`, each query alone, 20 passes):
at a gap of 4 they read 100–250 values of a block alone, which costs more than the decode in the search path (a value
read alone there costs more than the bench's 4 ns), and "from" took 1.86–1.91 ms against 1.65 (the base) and 1.69–1.71
(control, `perq/heavy-base.txt`). At 16 their blocks are decoded and p99 is the control's, while `sorted` keeps its
p50 and `facet` most of its gain. A gap of 16 bounds the single reads of a block at 65 (`1 023 / 16 + 2`), so no
separate cap is needed. The value read alone also left `ForBuf::get`'s hot path (it takes the slow path), which keeps
the scan's path as small as before: with both, the dense cursors are within 4 % of the base, faster (`check15/`).

## 5. The change, checked against the base in one session (`check15/`, context)

The adapter and the segment bench of the change as committed (`adapter-persia-wip15`, `bench-segment-wip15`) against
`9702683`'s, alternating, twice:

| | base r1 / r2 | 15.2.15 r1 / r2 |
|---|---|---|
| `sorted` p50 / p99 (ms) | 0.384 / 0.841, 0.428 / 0.850 | 0.220 / 0.847, 0.221 / 0.850 |
| `facet` p50 / p99 (ms) | 0.640 / 1.550, 0.651 / 1.614 | 0.351 / 1.693, 0.355 / 1.567 |
| `facet` mean (ms) | 0.643, 0.651 | 0.415, 0.417 |
| the five heaviest `facet` queries alone, p50 (ms) | 1.67 1.42 1.12 1.10 1.05; 1.63 1.43 1.12 1.05 1.01 | 1.76 1.49 1.12 1.16 1.09; 1.78 1.52 1.16 1.13 1.09 |
| `segment_columns/numeric_key_cursor` (µs) | 233, 236 | 228, 226 |
| `segment_columns/keyword_ords_cursor` (µs) | 793, 797 | 766, 763 |
| `segment_columns_sparse/numeric_keys` (µs) | 78, 80 | 24, 24 |
| `segment_columns_sparse/keyword_ords` (µs) | 174, 171 | 70, 71 |

The heaviest `facet` queries stay 0–9 % slower than the base: dense enough that most of their blocks decode, they
keep the per-block cost of holding the block, which 15.2.40's fewer lookups are measured against.
