# Finding: where `sorted` and `facet` spend their time at the 200k tier (ROADMAP 15.2.14)

Status: measurement only, 2026-12-03, no code change. Internal, single desktop, not publishable (BENCHMARKS.md §1,
§12). Every number names its record, run or bench and its file under `docs/perf/data/2026-12-03-sorted-facet-profile/`
(its `README.md` names each file); nothing here is a product claim. Measured at `a7ed4c2` (ROADMAP 15.2.39's fix, the
block cache's order kept as a list), the head on which the two rows read 2.67x / 2.59x and 3.72x / 3.78x Tantivy at p99
and 4.60x and 4.67x at p50 (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.39.md`).

**In one paragraph.** The column time is **not** decode per document and **not** cache misses: it is **whole FOR
blocks decoded for a few of their values, again on every query**. A `sorted` query reads 3 326 sort keys and decodes
170.6 column blocks of 1 024 values to do it (19.5 keys per decoded block); a `facet` query reads the ords of about
4 600 documents and decodes 334 blocks of its keyword column's two FOR columns (about 28 values per decoded block of each
column). `ForBlock::unpack` alone is 34 % of `sorted`'s cycles and 38 % of `facet`'s; with `decode_into`, `raw` and
the buffer's `memset`, the decode is 41–42 % and 50 % (self time); with the column block's read around it (the framed
block from the cache, the readers and buffers) 49 % and 59 %. A block decoded by one query is decoded again by the
next: the block cache keeps the framed bytes, and each reader keeps its one decoded block to itself (SPEC §10.6).
Warm, the cache misses nothing (0 misses over 4 000 queries of each row); it is looked up 1 099 times per `sorted`
query and 1 165 per `facet` query, and its `touch` and lock take 6–11 % (the lock contended by the rayon views 2–4 %).
Scoring that the sort does not need is small: 1.1–1.2 % of `sorted` (`WordMatcher::score`, `bounded_norm`,
`load_freqs`); the matcher's other 4.2–4.3 % finds the matches, which the sort needs. The per-view merge and the page
are 1.4–1.6 % inclusive. `facet` collects every match into a bitmap before counting (7.7 % for the bitmap, the walk
that fills it and the per-document count). Three causes, one leaf each: the decode (15.2.15, existing), the cache's
lookups and lock on the column path (15.2.40), and the facet's match set and per-document count (15.2.41); the scoring
is not opened on its own, and 15.2.15 already names skipping it as a candidate.


## 1. Method

- **Machine and state**: the 15.2.8 machine (AMD Ryzen 5 3600, Linux 7.0.0-31, rustc 1.99.0). The profiling state
  read back before and after every run, never changed (`machine-state.log`: every read `12 performance`,
  `perf_event_paranoid 1`, `kptr_restrict 1`, with the 1-minute load and temperatures).
- **Binaries** (`binaries.sha256`): at `a7ed4c2`, `adapter-persia` (plain release), the frame-pointer adapter (built
  with `-C force-frame-pointers=yes` in its own target dir, for call graphs: DWARF does not unwind these binaries),
  the bench binaries `search`, `segment` and `keyword_columns`; context builds, never committed: `search` with
  `relaxed_facets` on the 13-segment fixture (`13seg.patch`: `collection_in(13)` instead of `collection(4, false)`,
  the same schema and documents, a policy that keeps the 13 segments, asserted), and `adapter-persia-instr14`
  (`instr14.patch`: counters of `ForColumn::with_block` calls, `ForBuf` decodes, `ForBuf::get` and `get_range`
  calls, written when the database's cache drops).
- **Index**: `profile-persia-t33-after` (84 250 720 bytes, six segments), checked by size before every run.
- **The rows** (`scripts/p14.sh`): `adapter-persia profile --kinds sorted` and `--kinds facet` over all 200 queries of
  each (`queries-1.jsonl`; `sorted`: one word, sorted by `popularity` descending, a numeric column; `facet`: one word,
  a facet of `category`, a keyword column, size 10). The block cache before and after a row: one cold pass from a
  fresh open (`--passes 1 --warmup-passes 0`: `counters_after_warmup` is what the open read, `counters_after_timed`
  after the row), and 20 warm passes after one warm-up; r1 and r2.
- **Records**: `perf record -e cycles:u -F 4000` over 100 passes of each row, plain build (self time, `--sort sym`)
  and frame-pointer build (`--call-graph fp`), each row twice, alternating (`sorted-self-r1`, `sorted-fp-r1`,
  `facet-self-r1`, `facet-fp-r1`, then r2). Self time grouped into cost categories by symbol name
  (`scripts/classify14.awk`, first match wins); call graphs folded into period-weighted inclusive shares of groups of
  function names, each frame's own name taken alone (`scripts/incl14b.sh`, `perf/*-fp-r*.incl2.txt`). The first fold
  (`scripts/incl14.sh`, `perf/*.incl.txt`, kept for the record) matched substrings of whole frames, generic
  parameters included, so some of its shares were wrong (corrected after the range review). Inlined functions leave
  no frame of their own, so an inclusive share is reliable only for a function the compiler kept out of line
  (`ForBuf::get_slow` is `#[inline(never)]`; `ForColumn::with_block` is inlined and reads low). The per-view merge
  and the page, and their self shares: `scripts/merge14.sh`, `perf/merge.txt`.
- **Counts** (`count/`): the counting adapter over 1 and 3 passes of each row from a cold open; per query = (3 passes −
  1 pass) / 400, so the warm-up's misses fall out. Twice: equal to the count.
- **Benches** (`bench/`, criterion, each in its own `CRITERION_HOME`, `--save-baseline p14-r1` then `p14-r2`): the
  four column benches the leaf names, which are in `crates/persia-engine/benches/segment.rs` (group
  `segment_columns`), not in `keyword_columns.rs` as the leaf says; `keyword_columns.rs`'s own groups
  (`search_keyword_columns`, `_pool`, `_write`); `search.rs`'s `search_relaxed/facets/{fill,fill/plain,top}` on its
  4-segment fixture and on the 13-segment one, and `search_suite/{sorted,facets,term}` (context). Two `perf record`s
  each of the 13-segment `facets/fill` and of `segment_columns/keyword_ords_cursor` (`--profile-time 8`), reported over
  the last 7.5 s of each record so the fixture's build falls out (`*.window`).


## 2. The block cache before and after a row (`prof/`)

| row | before (the open) hits / misses / entries / bytes | after one cold pass | lookups per warm query | warm misses |
|---|---|---|---|---|
| `sorted` | 0 / 12 / 12 / 196 608 | 219 494 / 1 455 / 1 455 / 23 587 936 | 1 099.1 | 0 of 4 396 580 |
| `facet` | 0 / 12 / 12 / 196 608 | 232 509 / 1 438 / 1 438 / 23 186 992 | 1 164.5 | 0 of 4 657 860 |

(r1 and r2 equal; capacity 67 108 864.) A row's working set, 23 MB, is read once, by its first pass, and stays: **cache
misses are not where the time goes**. The cache's own work per lookup is (§4).

Latency (context, `prof/*-warm-r*.json`, 4 000 queries): `sorted` p50 0.451 / 0.452 ms, p99 0.860 / 0.853; `facet`
p50 0.694 / 0.686, p99 1.628 / 1.500. Cold pass (200 queries): `sorted` p50 0.505 / 0.508; `facet` 0.754 / 0.765.


## 3. Where the cycles go

### 3.1 Self time by category (`perf/*-self-r*.classified.txt`)

| category | `sorted` r1 / r2 | `facet` r1 / r2 |
|---|---|---|
| column FOR decode (`ForBlock::unpack`, `decode_into`, `raw`, the buffer's `memset`) | **40.9 / 41.7 %** | **49.9 / 49.7 %** |
| column block read (`Stream::block`, `read_into`, `ForColumn`, `ForBuf`, readers) | 7.6 / 7.6 % | 8.9 / 8.9 % |
| block cache + lock (`State::touch`, the map, `Mutex::lock_contended`) | 10.8 / 11.0 % | 6.4 / 6.7 % |
| sort / top-k (`top_sorted`, `compare_local`, `SegmentKeys`; `TopK` for `facet`'s page) | 12.4 / 11.5 % | 2.1 / 2.0 % |
| matcher + scoring (`WordMatcher`, `bounded_norm`) | 5.0 / 4.9 % | 9.0 / 9.2 % |
| postings walk (`Postings::advance`, `advance_to`, `load_freqs`) | 6.4 / 6.4 % | 4.3 / 4.1 % |
| facet counting + match set (`KeywordOrds::ords`, `FacetCounter::add`, `collect_where`, `roaring`) | — | 7.8 / 7.7 % |
| alloc + copy | 4.9 / 4.8 % | 3.3 / 3.4 % |
| request / response, other | 1.6 / 1.8 % | 1.0 / 1.2 % |

(Symbols at 0.2 % and above; the rest is under 11 % of `sorted` and 9 % of `facet`.) The largest symbols:
`ForBlock::unpack` 33.7 / 34.4 % and 38.4 / 38.3 %; `top_sorted` 9.4 / 8.6 %; `Stream::block` 5.5 / 5.6 % and 3.2 /
3.2 %; `State::touch` 5.4 / 5.6 % and 3.8 / 4.0 %; `Mutex::lock_contended` 4.4 / 4.4 % and 1.8 / 2.0 %;
`decode_into` 3.7 / 3.7 % and 4.1 / 4.1 %; the `memset` 3.5 / 3.6 % and 4.1 / 4.1 %; `WordMatcher` (its three
symbols) 5.0 / 4.9 % and 9.0 / 9.2 % (`perf/*-self-r*.self.txt`). Of `WordMatcher`'s share in `sorted`,
`advance` and `next` are 4.3 / 4.2 % (stepping the postings to the next match, which a sort needs) and `score` 0.7 /
0.7 %; with `bounded_norm` (0.20 / 0.21 %) and `load_freqs` (0.22 / 0.25 %) the scoring a `popularity` sort does not
need is 1.1 / 1.2 %.

### 3.2 Who decodes, inclusive (`perf/*-fp-r*.incl2.txt`)

| function (inclusive, once per sample; out of line unless noted) | `sorted` r1 / r2 | `facet` r1 / r2 |
|---|---|---|
| `top_sorted` (the sort's walk) / `ords_into` (the facet's ords) | 87.1 / 87.4 % | 57.1 / 56.6 % |
| `consider` (the sort's per-match step) / `collect_where` (the facet's walk) | 57.6 / 58.3 % | 22.4 / 22.6 % |
| `get_slow` (a key, a start or a norm in another block than the one buffered) | 47.0 / 47.6 % | 27.2 / 26.9 % |
| `ForBlock::decode_into` | 35.9 / 36.9 % | 39.7 / 39.8 % |
| `ForBlock::unpack` | 29.4 / 30.1 % | 32.6 / 32.8 % |
| `ForColumn::with_block` (inlined into its callers in this build; reads low) | 12.9 / 12.5 % | 7.6 / 7.0 % |
| `State::touch` / `Mutex::lock_contended` | 7.3 / 6.1 %, 4.8 / 4.5 % | 5.0 / 4.8 %, 2.0 / 1.9 % |
| `keywords` (the view's dictionary, per query) | — | 5.4 / 5.4 % |
| `roaring::` (the match set; any frame) | 0.3 / 0.2 % | 3.8 / 3.9 % |
| scoring (`WordMatcher::score`, `bounded_norm`, `load_freqs`) | 1.6 / 1.7 % | 2.5 / 2.5 % |
| the per-view merge and the page (`page_hits`, `merge`, `FacetCounter::merge` / `finish`; `perf/merge.txt`, r1) | 1.6 % | 1.4 % |

A sample's stack under `unpack` reads `top_sorted` → `consider` → `local` → `SegmentKeys::key` → `ForBuf::get_slow` →
`ForBuf::load` → `ForColumn::with_block` → `ForBlock::decode_into` (`perf/sorted-fp-r1.unpack-stacks.txt`, three raw
call chains from the record); for `facet`, `FacetCounter::add` → `KeywordOrds::ords` → `ords_into` → the starts' and
ords' `ForBuf`s (`perf/facet-fp-r1.unpack-stacks.txt`).

### 3.3 How many decodes (`count/summary.txt`)

| row (per query, warm) | `with_block` calls | `ForBuf` decodes (1 024 values each) | key reads (`ForBuf::get`) | ord ranges (`get_range`) | reads per decode |
|---|---|---|---|---|---|
| `sorted` | 330.8 | 170.6 | 3 326.1 | 0 | 19.5 |
| `facet` | 345.2 | 333.6 | 9 207.0 (two starts per document) | 4 603.5 | about 28 documents per decoded block of each column |

(Counts over 3 passes minus 1 pass, divided by 400; r1 and r2 identical.) Each view keeps its one decoded block
(`ForBuf`, ROADMAP 5.3.16), so a block is decoded once per view per query, and a reader in docid order never decodes
a block twice: **the decode is per block, not per document.** But a block of 1 024 values is decoded for 20–28 of
them, 2–3 %, and decoded again by the next query. `sorted` fetches each block twice (330.8 `with_block` for
170.6 decodes: the lead column's bounds check, `block_loses`, reads the block before the key read decodes it); `facet`
about once. The format already reads one value from a packed block without decoding the rest (`ForBlock::get`,
`persia-format`), which no search reader uses: the cursor-less `ForColumn::get` decodes the whole block too
(`decoded`, a one-block memo under a mutex).


## 4. The causes, and what the leaf named

| what the leaf asked | found | share | leaf |
|---|---|---|---|
| decode per document | no: whole 1 024-value blocks decoded per view per query for 20–28 reads each, again every query | decode 41–50 % self, 49–59 % with the column block's read | **15.2.15** (existing) |
| cache misses | no: 0 warm misses; but 1 099–1 165 lookups per query, `touch` and the lock 6–11 %, the lock contended by the parallel views 2–4 %, each `sorted` block fetched twice | 6–11 % | **15.2.40** (new) |
| scoring that the sort does not need | yes, in `sorted`, but small: `WordMatcher::score`, `bounded_norm`, `load_freqs` | 1.1–1.2 % self, 1.6–1.7 % inclusive | none of its own (a candidate of 15.2.15) |
| the per-view merge | no: `FacetCounter::merge` 0.06–0.08 % and `page_hits` 0.02–0.05 % self; with the page, inclusive | 1.4–1.6 % | none |
| (not named) the facet's match set | `facet` collects every match into a `RoaringBitmap`, then counts its documents one by one | 7.7–7.8 % self | **15.2.41** (new) |

The sort's own per-match step (`top_sorted`'s self time, `compare_local`: 11.5–12.4 % of `sorted`) is every match's
key compared to the heap's worst; it shrinks with the key read and is not opened as a cause of its own. `facet`'s
`keywords` (5.4 %) is the view's dictionary handed out per query from the cache (ROADMAP 7.5.5); it is part of
15.2.40's lookups. The first version of this note named the scoring at 4.9–5.0 % (the whole of `WordMatcher`) and
opened a leaf for it; the range review showed most of that share is the walk to the next match, and the leaf was
dropped before the branch merged (its number given to the facet's).


## 5. The benches, run twice (`bench/bench-table.txt`; means, `p14-r1` → `p14-r2`)

| bench | r1 | r2 | r2 / r1 |
|---|---|---|---|
| `segment_columns/numeric_key_scan` (50 000 keys, no cursor) | 1 540.9 µs | 1 515.2 µs | −1.7 % |
| `segment_columns/numeric_key_cursor` | 229.8 µs | 227.3 µs | −1.1 % |
| `segment_columns/keyword_ords_scan` | 4 615.9 µs | 4 467.9 µs | −3.2 % |
| `segment_columns/keyword_ords_cursor` | 801.0 µs | 780.7 µs | −2.5 % |
| `search_relaxed/facets/fill` (4 segments) | 12 003.2 µs | 12 048.9 µs | +0.4 % |
| `search_relaxed/facets/fill/plain` (4 segments) | 1 286.4 µs | 1 241.8 µs | −3.5 % |
| `search_relaxed/facets/top` (4 segments) | 11 011.7 µs | 10 987.2 µs | −0.2 % |
| `search_relaxed/facets/fill` (13 segments, context) | 13 744.6 µs | 13 723.9 µs | −0.2 % |
| `search_relaxed/facets/fill/plain` (13 segments) | 1 364.4 µs | 1 360.0 µs | −0.3 % |
| `search_relaxed/facets/top` (13 segments) | 12 237.4 µs | 12 265.4 µs | +0.2 % |
| `search_keyword_columns/sort_price` | 784.1 µs | 763.5 µs | −2.6 % |
| `search_keyword_columns/sort_sku` | 962.4 µs | 955.5 µs | −0.7 % |
| `search_keyword_columns/score_facet_sku` | 4 412.3 µs | 4 419.4 µs | +0.2 % |
| `search_keyword_columns/sort_sku_facet_sku` | 4 802.8 µs | 4 755.4 µs | −1.0 % |
| `search_suite/sorted` (context) | 175.8 µs | 179.1 µs | +1.9 % |
| `search_suite/facets` (context) | 320.1 µs | 296.5 µs | −7.4 % |

Every bench the leaf names reproduces within 3.5 % on the second run; of the context benches `search_suite/facets`
moves 7.4 %. The rest of `keyword_columns.rs` (the `_pool` and `_write` groups) are in `bench-table.txt`, within 3.8 %.

What they say about the causes:

- The column benches read every document, densely: the cursor reads 50 000 keys in 228–230 µs (4.6 ns each, a
  decoded block serving all 1 024 of its values), the cursor-less scan in 1 515–1 541 µs, 6.7x more, through
  `ForColumn::get`'s memo under a mutex. The harness's rows are the sparse case these benches do not cover: 20–28
  values read per decoded block. 15.2.15's before/after needs a sparse column bench (keys of every 50th to 100th
  document) beside these.
- `keyword_ords_cursor` (two records, the last 7.5 s each, `perf/bench-segment-r*.window.classified.txt`):
  `ords_into` and its closure 54 %, `unpack` 16 %: dense, the per-document work of `ords_into` (the starts read, the
  increasing check, the reservation) outweighs the decode.
- `facets/fill`: 12.0 ms against 1.24–1.29 ms without facets (4 segments), 13.7 against 1.36 ms with 13: the
  whole bench is 14 % slower with 13 segments than with 4. Its record (13 segments, the last 7.5 s,
  `perf/bench-search-13seg-r*.window.classified.txt`) is the relaxation's walks (`Disjunction` 12.6 %, `WordMatcher`,
  `Postings::advance`: matcher, scoring and postings 30 %), with the column decode at 4.4–4.6 %: the bench counts
  facets over L2's steps (ROADMAP 8.1.9), which the harness's `facet` row (`relax: false`) does not, and over a
  10-value `tag` column read densely. It is not a proxy for the row's column path.


## 6. What the leaf's [T] asked

The finding names where the column time goes (§3, §4), with `BlockCacheStats` before and after a row (§2), `perf
record` of the adapter on both rows (§3) and of the benches (§5), and the bench numbers reproduce within range on a
second run (§5). One correction to the leaf's text: the four column benches are in `benches/segment.rs`, not
`benches/keyword_columns.rs`.
