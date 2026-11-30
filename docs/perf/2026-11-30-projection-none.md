# Fix: a hit with `projection: "none"` reads no `DocStore` row (ROADMAP 15.2.20)

Status: fix with its before/after, 2026-11-30. Internal, single desktop, not publishable (BENCHMARKS.md §1, §12).
Every number names its run or bench id. Follows `docs/perf/2026-11-30-root-profile.md`, whose cost 1 was the
page's document rows: with the harness's request (`projection: "none"`, the id alone) every hit still read its
whole `DocStore` row, 22 % (`term`) / 25 % (`and`) of the CPU samples, serial on the calling thread, one 16 KiB
zstd block decoded and CRC-checked per hit.

## 1. The change

`SearchView::identity` (`crates/persia-engine/src/view.rs`): a document's id and blob reference with no stored
field. The segment view reads `Segment::id_of` and `Segment::blob_ref`, the `IdList` and `BlobRefs` record arrays
of SPEC §5.3.6 (each `doc_count` records in docid order, small beside the store and cacheable), and never the
`DocStore` row; the memtable keeps the default (its in-memory row decoded, the fields dropped); the interrupt wrapper
delegates. `CollectionViews::page_hits` (`db/search.rs`) takes it when the projection is `none`; `all` and a list
keep reading the row. Hits, scores, sort values and the response are unchanged: SPEC §7.5.1 already defined `none`
as the id and the blob reference, and gains one sentence saying where they are read from, so a damaged row fails
only a search whose projection is not `none`, and a damaged `IdList` or `BlobRefs` record only a search whose
projection is `none` (the row carries the id and the blob reference too; `verify` checks that they agree, ADR-0031).

Tests: `segment::sections::identity_reads_no_document_row` (both rows of a fixture overwritten with `0xff`:
`document` fails as a corruption, `identity` returns the id and the blob reference; a damaged `IdList` record and a
trailing byte in a `BlobRefs` record fail `identity` as corruptions of their section) and
`database_block_cache::a_projection_none_search_reads_no_document_row` (three rows of about 64 KiB each on a cache
of capacity 0, where every block read is a miss: `none` returns the same ids with no field and decodes at least 12
blocks fewer than `all`). Mutation check: `page_hits` ignoring the projection, and the segment view reading the
row for `identity`, each fail the database-level test; the files were restored byte for byte. `cargo test -p
persia-engine` (the differential suite included) and `cargo test -p persia` pass unchanged; clippy and fmt clean.
After review, `projection_identity` (three database-level tests over a merged segment, two flushed ones and a memtable
holding new documents and new versions, documents with and without blobs): for a term query, a sorted query paged by
cursor (the second page after either projection's cursor) and a relaxed search, every `none` hit equals the `all` hit
with its fields dropped, bit for bit in the score, the sort values, the location, the relaxation step and the cursor.
Its mutation check: the segment view's `identity` dropping the blob reference, reading the next docid's id, the trait
default (the memtable's path) dropping the blob reference, and `page_hits` swapping the two paths, each fail all
three tests; the trait default keeping the fields is an equivalent mutant (`page_hits` applies the projection after
the read, which drops them), noted and not counted. The files were restored byte for byte.

## 2. Microbench: `facade_projection` (criterion, `crates/persia/benches/search.rs`, new)

The harness's exact request with `projection` `none` against `all`, on the 50 000-document, 13-segment fixture, on
the default block cache (`cache`) and on none (`no_cache`, `block_cache_bytes(0)`). `before` is the
`--save-baseline before` run at the commit before the fix (the bench committed first), `after` the `--baseline
before` run at the fix; means, µs.

| Row | `cache/none` before → after | `cache/all` before → after | `no_cache/none` before → after | `no_cache/all` |
|---|---|---|---|---|
| `term` | 168.6 → 162.0 (**−3.2 %**) | 168.8 → 167.6 (−1.1 %) | 899.2 → 897.7 (−0.2 %) | 899.0 → 902.3 |
| `and` | 251.3 → 244.3 (**−2.9 %**) | 252.0 → 249.5 (−0.6 %) | 1 010.7 → 1 026.3 (+1.7 %) | 1 013.5 → 1 005.9 |
| `term_mid` | 155.9 → 150.4 (**−3.6 %**) | 154.2 → 154.1 (−0.2 %) | 924.1 → 858.4 (−6.9 %) | 921.9 → 926.3 |
| `term_rare` | 43.0 → 38.4 (**−10.6 %**) | 42.2 → 43.2 (+1.6 %) | 854.6 → 847.9 (+0.3 %) | 849.2 → 833.8 |
| `and_rare` | 76.8 → 71.6 (**−6.4 %**) | 77.0 → 75.1 (−1.6 %) | 994.8 → 990.3 (−0.3 %) | 993.4 → 985.4 |

On the default cache the `none` rows gain 3–11 % and the `all` rows stay within their range (the fix does not touch
them). The fixture's store fits the 8 MiB cache for the most part, so the rows read is a cache hit and a CBOR
decode there: 4–6 µs for 10 hits. The `no_cache` rows do not isolate the row read: with no cache every read decodes a
16 KiB block, the `IdList`'s record ends and record included (two or three blocks per hit), about as many as the
row's, so that variant measures "decode everything" and moves within ±2 % (one row −6.9 %). The 200k index, whose
store is ten times the cache, is where the fix shows. It is also where the other side shows: on that index with a
cache under 4 MiB, `none` is slower than `all`, that is, slower than the row path it replaced (`docs/perf/2026-11-30-cache-sweep.md`
§2.2 item 7: cache 0, `term` 0.847 against 0.767 ms at p50, `and` 0.541 against 0.492; 1 MiB, `term` 0.611 against
0.593; with about the same misses per query, so each `IdList` miss costs more than a row miss; §4 there has the
reading of the code and 15.2.26 the fix proposed). At the 8 MiB default and above `none` is the faster, by the
whole row read.

## 3. The harness's rows, context (`adapter-persia profile`, the 200k index of the root profile, 6 segments, 20 passes)

Before (`7f3fdd2`, the root profile session's three runs of each row) and after (`06ce33c`, one run), p50 / p99 ms,
and the block cache's misses per timed query at the 8 MiB default:

| Row | before p50 / p99 | after p50 / p99 | misses per query before → after |
|---|---|---|---|
| `term` | 0.458–0.470 / 0.766–0.799 | **0.212 / 0.538** (−54 % / −30 %) | 24.6 → 13.8 |
| `and` | 0.367–0.378 / 0.860–0.898 | **0.305 / 0.775** (−17 % / −10 %) | 33.9 → 29.8 |

`term` reads as the root profile predicted (half of its latency was the rows). `and` gains less, and keeps 29.8
misses per query at 8 MiB. What those misses decode, from the sweep's profile at 8 MiB (`docs/perf/2026-11-30-cache-sweep.md`
§3, `and`, `none`): the `IdList` and `BlobRefs` records of its hits 19.5 % of the samples, the postings 9.1 %, the
term info 6.8 %, every decode 36.1 %; so most of what the `and` row still decodes is the id lookups of its page,
not its two terms' blocks (`term`, `none`, the same size: `IdList` 7.9 %, postings 4.3 %, term info 2.9 %). The
sweep's §2 measures what each cache size leaves of them.

## 4. The eligible rows (`benches/compare`, 200k tier, persia and Tantivy, 5 measured repetitions)

Before: run `2026-11-30-200k-7f3fdd271b5b` (`docs/benchmarks/compare-2026-11-30-200k.md`, persia at `7f3fdd2`).
After: run `2026-11-30-200k-06ce33c969da` (`docs/benchmarks/compare-2026-11-30-200k-after-15.2.20.md`, persia at
`06ce33c`, this fix; results SHA-256 `0c7a95ba612bf8f491436af158251aaca1ab19a2e6230cdc6ba48634c27f758a`). Both
eligible (`eligible: true`, governor `performance`, no `--allow-noisy`, no discarded set), the same machine, pins,
data and protocol; medians of 5 measured repetitions, ranges in parentheses.

| Row | before p50 / p99 ms | after p50 / p99 ms | change | Tantivy (after run) p50 / p99 | ratio before → after |
|---|---|---|---|---|---|
| `term` | 0.445 (0.443–0.456) / 0.712 (0.696–0.730) | **0.212 (0.206–0.215) / 0.519 (0.504–0.541)** | **−52 % / −27 %** | 0.086 / 0.124 | 5.2x / 5.7x → **2.5x / 4.2x** |
| `and` | 0.361 (0.359–0.378) / 0.822 (0.807–0.867) | **0.294 (0.291–0.302) / 0.739 (0.737–0.753)** | **−19 % / −10 %** | 0.081 / 0.237 | 4.6x / 3.6x → **3.6x / 3.1x** |

The `term` row reads as the root profile predicted (0.445 → about 0.22–0.25 expected; 0.212 measured): the rows
were half of its latency. The `and` row gains less than its 25 % share of samples suggested (−19 % at p50); why is
under Hypotheses below. The other core rows, which also read a page of 10 hits, move too (`phrase` p99
1.680 → 1.606, `filtered` 0.981 → 0.827, `sorted` 1.326 → 1.115, `facet` 2.053 → 1.804 ms), and the provisional
verdict goes from NO-GO to IN-BETWEEN. **Area 1's exit (3x at p50 and p99) is still not met**: `term` p99 4.2x,
`and` 3.6x / 3.1x. The next cost is the block cache at its default (`docs/perf/2026-11-30-cache-sweep.md`), then
`term`'s long-list walk (15.2.18's territory).

### Hypotheses (not measured here)

- **Why `and` gains less than its share of samples.** The sweep's profile at 8 MiB (§3 there, `and`, `none`) has the
  id lookups of its page at 19.5 % of the samples, more than `term`'s 7.9 % at the same size: the `and` row's hits
  spread over more `IdList` blocks than `term`'s, so its page's `identity` reads miss the 8 MiB cache more often
  (29.8 misses per query against 13.8), and a miss there costs at least what a row miss did (the sweep's §2.2 item 7).
  So part of what the fix removed from `and` came back as `IdList` misses on the calling thread. Measured only as
  the shares above; a run of `and` with the `IdList` pinned, or 15.2.26, would test it.

[T] of 15.2.20: `facade_projection/<row>/none` shows the row read gone on the default cache (−3 to −11 %; the
`no_cache` variant does not isolate it, §2); the `benches/compare` `term` and `and` rows before/after above,
eligible, on the 15.2.8 machine; the differential suite and the projection tests pass unchanged.
