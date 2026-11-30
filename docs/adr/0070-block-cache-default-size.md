# ADR-0070: The block cache's default size is half the container's length at the open, at least 64 MiB

- Status: proposed; amended 2026-11-30 (ROADMAP 15.2.25: the original decision below was a fixed 64 MiB, measured on
  the 200k tier; the amendment at the end makes it half the container's length at the open, at
  least 64 MiB, after the 500k grid)
- Date: 2026-11-30
- Related: SPEC §10.6, §14; ROADMAP 15.2.4, 15.2.21, 15.2.25, 10.2.5, 11.4.7; ADR-0063 (amended 2026-11-28);
  `docs/perf/2026-11-30-cache-sweep.md`, `docs/benchmarks/compare-2026-11-30-200k-after-15.2.4.md`

## Context

Every segment a database opens reads its block-framed sections through one cache of decoded blocks (SPEC §10.6),
sized by `OpenOptions::block_cache_bytes` (ADR-0063 amended). Its default, `BlockCache::DEFAULT_CAPACITY`, was
8 MiB: the value the engine started with, which SPEC §10.6 named as not measured and left to ROADMAP 15.2.4.

The root profile of the comparison harness's `term` and `and` rows (`docs/perf/2026-11-30-root-profile.md`, run
`2026-11-30-200k-7f3fdd271b5b`) found a warm run decoding the same postings, term-info and record-array blocks
again on every query: the index's blocks evict each other in 8 MiB. The sweep of ROADMAP 15.2.21
(`docs/perf/2026-11-30-cache-sweep.md`, head `06ce33c`) measured the hit rate against the capacity on the 200k
index (200 000 documents, 82 MB on disk, six segments), both rows, projections `none` (the harness's, the id alone)
and `all` (the default projection, SPEC §7.5.1), two repetitions, with the block cache's counters read per timed
query:

- at 8 MiB a warm `term` query still missed about 14 times and an `and` query about 30 (`none`); every miss is one
  16 KiB block decoded (zstd) and CRC-checked, about 10 µs;
- the decoded working set of a row's 200 queries is 24–29 MB with `none` and 44–47 MB with `all`;
- from 32 MiB (`none`) and 64 MiB (`all`) the misses are 0 and the latencies stop moving; 128 and 256 MiB add
  nothing.

The sweep's §5 wrote the size the data suggests as text, for this decision: 32–64 MiB on an index of this size, or a
rule tied to the index's size, the cost being RAM and nothing at the open.

## Decision

1. **`BlockCache::DEFAULT_CAPACITY` is 64 MiB.** It is the default of a `Db`'s cache (`OpenOptions::block_cache_bytes`,
   SPEC §10.6 and §14) and of the per-process cache of segments opened outside a database (`BlockCache::shared`);
   `DatabaseOptions::block_cache` unset makes one of that size, as before. 64 MiB rather than 32: `all` is the
   default projection, and a request that reads its page's rows needs the rows' blocks cached beside the postings;
   32 MiB holds the `none` working set alone, which is the harness's shape, not the product default's.
2. **A fixed size, not a rule on the index's size.** The sweep's alternative (half the file, or the sum of the
   sections other than the store) would need the index's size at the open, before its segments are read, and a
   resize as the database grows through flushes and merges; today's cache has a capacity fixed at its creation,
   and nothing reads it back to grow it. The gain of a rule over a fixed value is not measured: the 500k tier
   (ROADMAP 15.2.25, the same grid) says whether the working set scales with the index, and a rule is reconsidered
   there if it does. A database whose working set is larger than this (more documents, a wider query stream than
   one row's 200 queries, several collections) sets its own size; the counters (`Db::block_cache_stats`) say when.
3. **The cost is memory and nothing else.** The cache holds at most its capacity in decoded bytes, reached only
   once that many blocks were read, and held until the `Db` closes; two `Db`s of one process cost twice (they never
   share one, ADR-0063 item 3). The open reserves nothing, so a `Db` that reads little costs little. The peak RSS of
   the harness's adapter at 8 MiB and at 64 MiB is recorded with the eligible run below.
4. **The change is a default, not a format or an API change.** `OpenOptions::block_cache_bytes` and
   `BlockCacheStats` are unchanged; a caller that wants the old size sets `block_cache_bytes(8 << 20)`. Nothing is
   on disk (SPEC §10.6: the cache holds no state of its own on disk). The CHANGELOG names the changed default
   without a number beyond the sizes.

## Evidence

Measure, then decide: the default changed in the same PR as one eligible `benches/compare` run at the chosen value
(the 200k tier, persia and Tantivy, 5 measured repetitions, no `--allow-noisy`), read against the batch's eligible
row at the 8 MiB default, `2026-11-30-200k-06ce33c969da` (`docs/benchmarks/compare-2026-11-30-200k-after-15.2.20.md`):
run `2026-11-30-200k-aa2c494eb5bb`, `docs/benchmarks/compare-2026-11-30-200k-after-15.2.4.md`, with its results SHA-256, the
block cache's hits and misses per `term` and `and` query at the new default (`adapter-persia profile --options`)
and the adapter's peak RSS at 8 MiB and at 64 MiB. Every number is in those two documents, none here: internal,
single desktop, not publishable (BENCHMARKS.md §1, §12).

## Consequences

- A `Db` on an index the size of the 200k tier reads a warm query without decoding a block again, with either
  projection; the time saved is the block decodes the sweep measured, on the calling thread for the page's records
  and the term info, on the pool for the postings.
- A process holding many `Db`s pays up to 64 MiB each. The server (ROADMAP 11.4.7) sizes its cache by its own flag,
  and whether its databases share one is decided there; this ADR sets the embedded default only.
- The facade's option table (`OpenOptions`), SPEC §10.6 and §14, the embedded API guide and the engine's docs name
  64 MiB; the tests that pinned the default (`crates/persia/src/options.rs`, `crates/persia/tests/block_cache.rs`,
  `crates/persia-engine/tests/database_block_cache.rs`) pin 64 MiB.
- Revisited by ROADMAP 15.2.25 (the 500k grid): if the working set scales with the index past 64 MiB, the leaf says
  so and this ADR is amended with the rule it chooses, in its own commit.

## Amendment (2026-11-30, ROADMAP 15.2.25): half the container's length at the open, at least 64 MiB

The 500k grid (`docs/perf/2026-11-30-cache-sweep.md` §7, the same day) read decision item 2's condition: the
working set scales with the index (`none` 24–29 → 47–61 MB, `all` 44–47 → 71–77 MB for a file 82 → 193 MB), and
at the decision tier a fixed 64 MiB holds the harness's `none` rows (0 misses) and not the default projection's
(`all`: about 13 misses per query, the rows' blocks, 2.5x the cached latency). Item 1's reason for 64 over 32 MiB,
that the default projection's rows are cached beside the postings, no longer held at 500k. So:

1. **The embedded default is a rule, the one §5 of the sweep named: `OpenOptions::block_cache_bytes` unset sizes
   the cache at half the container file's length at the open, at least 64 MiB** (`default_block_cache_bytes` in
   `crates/persia/src/options.rs`). At 200k that is 64 MiB, exactly where the eligible run `2026-11-30-200k-aa2c494eb5bb`
   was taken, so that run stays the rule's evidence there; at 500k it is 96 666 444 bytes (92.19 MiB), run as four
   more cells of the grid with 0 misses on every one (§7.6). Half the file leaves a margin over the largest working
   set at both tiers (0.57 of the file at 200k with `all`, 0.40 at 500k), and the floor keeps a small database
   from a cache smaller than what its queries decode. A set size is taken as it is.
2. **What item 2 objected to, answered.** The size is read once, at the open, from the file's length (a
   `metadata` call, no read of the file; a file the open creates, or one it cannot stat, counts 0 and gets the
   floor, and the open itself reports what is wrong with it); the cache is not resized as the database grows, and
   SPEC §10.6 says so: a `Db` that grows keeps its size until it is opened again, which is what a reader that
   refreshes on a timer or a writer that runs for days gets. Dead space counts in the length, so the size is a
   little generous before a compaction. No `OpenOptions` field or method changes: the setter is the same, the
   default is what changed, and `BlockCacheStats::capacity` reports the computed size.
3. **The cost is now in proportion to the index**, bounded and never reserved: a 1 GB index gets up to 512 MiB of
   decoded blocks per `Db` if its queries touch that much. SPEC §10.6 and the guide say when to set a size instead
   (many `Db`s in one process, a large index beside little memory). The engine's own default, `DatabaseOptions::block_cache`
   unset, and `BlockCache::shared` stay at the floor, `BlockCache::DEFAULT_CAPACITY` 64 MiB: the engine has no
   file length at hand, and the facade is where the file is.
4. **Not measured**: an eligible 500k `compare run` at the rule's value (15.2.8's 500k row is a session of its own);
   the rule at an index far larger than 500k (its working-set share may keep falling, which makes the rule
   generous, not short); a mixed query stream wider than one row's 200 queries, the margin's use.
5. **The rule has no ceiling, and that is a gap, not a decision** (found in the review of performance batch 2,
   PR #154). Half the length is unbounded above: a 20 GB container opens with a 10 GB cache per `Db`, filled only
   if its queries decode that much, and the two tiers measured (82 and 193 MB) say nothing about a container of
   several GB, where the share may fall (a cap costs nothing) or hold (a cap costs misses). A cap, fixed or a
   fraction of the machine's memory, is not set here, because no grid was run at that size and this ADR invents no
   number: ROADMAP 15.2.28 runs the grid on a far larger index and decides the ceiling from it. Until then SPEC
   §10.6 and the option's doc say the rule is unbounded and where it was measured, and a process on a large index
   beside little memory sets a size, as item 3 says.
