# Fix: the block cache's stale-entry compaction stalls one query (ROADMAP 15.2.39)

Status: measurement, fix and before/after, 2026-12-03. Internal, single desktop, not publishable (BENCHMARKS.md §1,
§12). Every number names its run, record or bench and its file under `docs/perf/data/2026-12-03-cache-order/` (its
`README.md` names each file); nothing here is a product claim. The leaf comes from
`docs/perf/2026-12-03-skip-entries-cache.md` §4.4: `State::compact` dropped the cache's stale order items in one pass
once they outnumbered the live ones twice over, looking every queued key up again, so a pass walked about three times
the cached entries on whichever query triggered it.

**In one paragraph.** Measured first on `origin/main` `e18bd82` (#161 merged) on the base-shape 200k index (§2), the
stall is still there: over the `term` row's 200 queries a pass runs on one query in 27.4 and walks 3 041 items in
39–41 µs on average, 54–60 µs at most; over `and`'s, one query in 31.7, 3 665 items, 50–55 µs, 86–97 µs at most;
105–127 cycles per lookup, 1.1–1.5 % of each row's cycles. Against the same build with compaction off, `term`'s p99.9
is 15–25 µs higher in all four pairs; `and`'s p99 is its own heavy queries'. The fix (§3, `a7ed4c2`): the
least-recently-used order is a doubly linked list threaded through a slab of the cached entries, so a use moves its
entry to the newest end in constant time and the order holds no stale item: there is no pass. After (§4): no lookup
touches more than 5 slots of the order, at least 99.98 % of lookups do their order work in under 1 µs, the cycles under
`compact` go from 103–108 per lookup on `term` to none, the counters are identical, and two eligible `benches/compare`
rows at the head read `term` p99 at **0.89x and 0.91x** Tantivy (0.116 and 0.115 ms) against 1.01x and 1.03x for the
same-session base (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.39.md`); `sorted` and `facet` p50 fall 11–12 %.


## 1. Method

- **Machine**: the 15.2.8 machine, AMD Ryzen 5 3600 (6 cores, 12 threads), Linux 7.0.0-31, rustc 1.99.0. The profiling
  state was read back before and after every run and never changed (`machine-state.log`: 197 reads from 20:33:54,
  the session's first, to the end of the session's measurements, every one `12 performance`, `perf_event_paranoid 1`,
  `kptr_restrict 1`, with the 1-minute load and the CPU temperatures). The desktop's own processes ran all along.
- **Heads**: base = `origin/main` `e18bd82`, built in a worktree with its own target directory
  (`binaries-before.sha256`, `binaries-after.sha256`: `adapter-persia-base`, `search-base`, `counters-base`); head =
  `a7ed4c2`, the fix (`adapter-persia-head`, `search-head`, `counters-head`). Every cargo command ran through the
  session's serialized wrapper (one job, `CARGO_BUILD_JOBS=2`, a `systemd-run` scope capped at 16 GiB); each build's
  exit status and each binary's freshness were checked before it ran (`scripts/build-base.sh`,
  `scripts/build-after.sh`).
- **Index**: `profile-persia-t33-after` (84 250 720 bytes, six segments, the base's shape; built by 15.2.33's trial
  config), checked by size before every run.
- **The rows** (`scripts/rows.sh`): `adapter-persia profile` over all 200 queries of the 200k `term` row and of `and`
  (`queries-1.jsonl`), 20 timed passes after one warm-up (4 000 timed queries), as 15.2.38's `termrow/`. Two capacities,
  as the leaf asks: `c64m`, `{"block_cache_bytes": 67108864}` (the default capacity, `BlockCache::DEFAULT_CAPACITY`),
  and `embedded`, no option (the embedded API's own size, half the container's length with 64 MiB as the floor, SPEC
  §10.6). **On this index they are the same size**: half of 84 250 720 bytes is below the floor, so both read
  `block_cache.capacity` 67 108 864 (`prof/*.json`), and neither row's working set fills it (1 488 entries, 24 155 393
  bytes for `term`), so no run evicts. The two columns are two more repetitions of one configuration.
- **What a pass costs, before** (context builds, never committed): `adapter-persia-instr`, the base with
  `instr.patch`, which logs every compaction pass (the lookup it ran on, the items before and after, its duration by
  `Instant`) and, with `PERSIA_T39_NO_COMPACT`, skips the pass (the order reserved up front so it never reallocates):
  the control for the tail a pass adds. Each run's lookups are checked against the cache's counters (`hits + 2 ·
  misses`: a miss looks its key up twice). `passes-*.csv` keeps the timed passes only (those past the warm-up's
  lookups). Order per run: plain base, instrumented, instrumented without compaction, for each row and capacity; run 1
  then run 2.
- **What a lookup's order work costs, after** (context build): `adapter-persia-instr-head`, the head with
  `instr-head.patch`, which times each `use_again` (the move to the newest end) and counts the slots it touches
  (`lookups-after.csv`). Its timer and counters make its own numbers larger than the work: they bound it.
- **Cycles per lookup**: `perf record -e cycles:u -F 4000 --call-graph fp` of frame-pointer adapters (built with
  `-C force-frame-pointers=yes`, their own target dirs; DWARF does not unwind these binaries) over 100 passes of each
  row with no start delay, so the record covers every lookup the process makes; each sample's period counted once per
  function on its stack (`scripts/fold39.sh`), divided by the lookups (`perf/*.summary`, `perf/*.fold`).
- **Criterion**: the base bench binary with `--save-baseline t39-before`, then the head's with `--save-baseline
  t39-after`, over `search_single_term_split/w3/{next,collect}`, `search_fixed_cost/term/current/execute`,
  `search_top10/` and `search_relaxed/`, compared from the two baselines' estimates (`criterion-compare.csv`); the
  rows that read slower then went through an alternating A/B (base, head, base, head; `ab/`) and, where it still
  differed, the same A/B with every function 64-byte aligned in both binaries (`ab-align/`).


## 2. Before: the pass on `origin/main` (`passes-before.csv`, `perf/before-*.summary`)

Timed passes of the instrumented base (4 000 queries per run; the plain base's latency beside it):

| row, capacity, run | passes | one query in | items | mean / longest pass (µs) | ns per lookup | p99 / p99.9 ms: plain, instrumented, no compaction |
|---|---|---|---|---|---|---|
| `term`, c64m, r1 | 146 | 27.4 | 3 041 → 1 488 | 40.6 / 59.8 | 26.1 | 0.122 / 0.152, 0.128 / 0.160, 0.117 / 0.138 |
| `term`, c64m, r2 | 146 | 27.4 | 3 041 → 1 488 | 39.7 / 58.9 | 25.6 | 0.124 / 0.149, 0.129 / 0.156, 0.114 / 0.137 |
| `term`, embedded, r1 | 146 | 27.4 | 3 041 → 1 488 | 39.1 / 56.0 | 25.1 | 0.131 / 0.163, 0.123 / 0.162, 0.131 / 0.145 |
| `term`, embedded, r2 | 146 | 27.4 | 3 041 → 1 488 | 40.0 / 54.1 | 25.7 | 0.127 / 0.158, 0.132 / 0.165, 0.126 / 0.140 |
| `and`, c64m, r1 | 126 | 31.7 | 3 665 → 1 800 | 54.5 / 87.5 | 29.3 | 0.342 / 0.373, 0.344 / 0.383, 0.333 / 0.440 |
| `and`, c64m, r2 | 126 | 31.7 | 3 665 → 1 800 | 51.6 / 97.1 | 27.7 | 0.342 / 0.397, 0.342 / 0.396, 0.346 / 0.377 |
| `and`, embedded, r1 | 126 | 31.7 | 3 665 → 1 800 | 51.0 / 86.4 | 27.4 | 0.331 / 0.381, 0.323 / 0.379, 0.340 / 0.419 |
| `and`, embedded, r2 | 126 | 31.7 | 3 665 → 1 800 | 50.0 / 86.8 | 26.8 | 0.345 / 0.395, 0.328 / 0.378, 0.347 / 0.389 |

- **How often, how long.** The pass runs once the order passes `2 · entries + 64` items and leaves the live ones, so
  its length is fixed by the entries cached and its period by the lookups between triggers (about 1 553 on `term`,
  1 865 on `and`); at about 57 lookups a query that is one query in 27–32, 3.2–3.7 % of the row's queries, more than
  the 1 % a p99 looks past. A pass is 39–41 µs on average on `term`, against its p50 of 0.064–0.067 ms, and 50–55 µs
  on `and`, against 0.076–0.079 ms: the query that carries it costs 58–63 % and 63–72 % more.
- **The tail it adds.** Against the same binary with compaction off, `term`'s p99.9 is higher by 22, 19, 17 and 25 µs
  in the four pairs, its p99 by 11 and 15 µs at c64m and −8 and +6 µs at embedded (the p99 query is at the edge of the
  3.6 % that carry a pass, so it moves by run). `and`'s p99 (0.32–0.35 ms) is set by its own heavy queries, and a pass
  does not move it (−19 to +11 µs, both signs).
- **Cycles.** In the frame-pointer records (101 passes, every lookup): `compact` inclusive 1.47 / 1.45 % of `term`'s
  cycles, **108.7 / 104.5 cycles per lookup** (`before-term-fp-r1`, `-r2`), 1.37 / 1.29 % of `and`'s, 127.0 / 119.4
  (`before-and-fp-r1`, `-r2`); `touch` with it 418 / 388 and 427 / 418 per lookup.
- The base's instrumented build measured again an hour later in the after chain gives the same: 146 and 126 passes,
  39.1–40.1 µs and 50.8–53.3 µs mean, 54.2–61.5 µs and 87.3–93.5 µs longest (`passes-after.csv`).

So the stall shows. The fix went ahead.


## 3. The fix (`a7ed4c2`)

`crates/persia-engine/src/segment/read/cache.rs`: `Order` is a doubly linked list through a slab of `Entry` slots
(key, value, cost, the older and newer neighbour's slot), with a free list so slots are reused; the map holds each key's
slot. A hit (`State::touch`) unlinks its entry and links it at the newest end; an insert pushes at the newest end and
evicts from the oldest while the bytes are over the capacity; a replaced item keeps its slot, gives its old bytes back
and becomes the newest; dropping a segment unlinks each of its entries. No `unsafe`, no new dependency, no format
change. The range review's fix-up hardens two paths that cannot happen (a free slot that is not in the slab is
dropped from the free list rather than linked; a key whose slot holds no entry takes a new one) and adds the key count
and the back-link checks to the tests below; the hit path the measurements timed does not change. What it keeps:

- **The order of eviction is the queue's.** The queue evicted the oldest live use; the list evicts its oldest entry,
  which is the same entry. `matches_a_least_recently_used_model` (proptest) checks hits, entries, bytes and the order
  itself op for op against a naive least-recently-used list (and, since the range review, each entry's back link and
  the newest end), over blocks of two segments, an item replaced by one of
  another type, a segment dropped, and capacities 0, 0–2 000 and `u64::MAX`.
- **The byte bound** (SPEC §10.6): the same loop, the same saturating arithmetic.
- **The cache's existing tests are unchanged** (their bytes; `order_stays_bounded_under_repeated_hits` reads
  `order.len()`, which the list counts by walking itself from the oldest, test-only, so a broken link shows).
- **The bound on per-lookup work**: `a_lookup_does_bounded_work_however_many_entries_are_cached` counts the slots a
  lookup reads or writes and the keys it hashes (test-only counters in `Order::get` / `get_mut` and in
  `KeyHasher::finish`) with 64 and with 4 096 entries cached, under three rounds of hits on the oldest entry (the
  queue's worst case: every hit leaves a stale item) and one in a stride, and asserts at most 6 slots and one key
  per lookup, the same at both sizes; the order holds exactly the cached entries after every hit. The key count was
  added after the range review: the old pass looked every queued key up again, which hashes them. A pass over the
  map or the slab that hashed nothing would still not show.

The leaf names the list, a clock, a compaction spread over lookups or a lower trigger as candidates. A clock does not
keep the least-recently-used order; a spread compaction or a lower trigger still looks every queued key up again, two
probes per lookup on average, where the list does none.


## 4. After

### 4.1 The order's work per lookup (`lookups-after.csv`, `perf/after-*.summary`)

| record | lookups | most slots | mean ns (timer included) | ≤ 100 ns | ≤ 250 ns | ≤ 1 µs | ≤ 10 µs | > 10 µs (longest) |
|---|---|---|---|---|---|---|---|---|
| `term`, c64m, r1 | 238 273 | 5 | 126.7 | 140 773 | 59 187 | 38 284 | 29 | 0 (8.7 µs) |
| `term`, c64m, r2 | 238 346 | 5 | 106.8 | 148 077 | 63 989 | 26 256 | 23 | 1 (38.9 µs) |
| `term`, embedded, r1 | 238 320 | 5 | 122.5 | 127 707 | 74 873 | 35 710 | 29 | 1 (10.0 µs) |
| `term`, embedded, r2 | 238 663 | 5 | 124.4 | 128 148 | 72 719 | 37 758 | 37 | 1 (11.2 µs) |
| `and`, c64m, r1 | 247 336 | 5 | 113.9 | 158 596 | 56 190 | 32 520 | 30 | 0 (9.2 µs) |
| `and`, c64m, r2 | 247 336 | 5 | 112.2 | 146 516 | 70 222 | 30 569 | 28 | 1 (23.8 µs) |
| `and`, embedded, r1 | 247 336 | 5 | 113.6 | 160 133 | 54 750 | 32 424 | 26 | 3 (26.6 µs) |
| `and`, embedded, r2 | 247 336 | 5 | 112.0 | 147 694 | 69 014 | 30 601 | 26 | 1 (17.6 µs) |

(Head instrumented build, whole process, warm-up included.) **No lookup touches more than 5 slots**, in any run;
at least 99.98 % (238 625 of 238 663 in the least) do their order work in under 1 µs, timer and counters included. The 0–3 lookups per run over 10 µs, of about
240 000, are not the work, five slot writes, but most likely the thread interrupted while timing them (inferred, not traced): the queue's pass,
by comparison, ran 146 times per run and never under 39 µs. **The longest single pass on the 200k `term` row: 54–61 µs
before, none after.**

Frame-pointer records, base and head alternating (after chain; base `fp`, head `fphead`):

| record | lookups | row cycles | `compact` per lookup | `touch` per lookup | `get_item` per lookup |
|---|---|---|---|---|---|
| `term` base r1 / r2 | 1 143 162 / 1 141 891 | 8.276 G / 8.318 G | **102.7 / 107.7** | 386.3 / 401.3 | 621.3 / 662.2 |
| `term` head r1 / r2 | 1 143 706 / 1 144 048 | 8.328 G / 8.474 G | **0 / 0** | 423.9 / 424.9 | 686.1 / 654.7 |
| `and` base r1 / r2 | 1 190 696 / 1 190 696 | 10.959 G / 11.009 G | 120.9 / 99.5 | 448.1 / 385.8 | 721.8 / 644.8 |
| `and` head r1 / r2 | 1 190 696 / 1 190 696 | 10.899 G / 10.857 G | 0 / 0 | 376.5 / 376.5 | 641.4 / 635.6 |

The pass's cycles per lookup go to none. What a hit costs in all is about the same on `term` (`touch` 424–425 against
386–401 with the pass included) and lower on `and` (377 against 386–448): the list's move touches the entry's two
neighbours and the newest entry, which a push at the back of a queue did not, so on `term` the steady cost of the
moves is about what the pass cost amortized. What changes is where it falls: evenly on every lookup, instead of 39–61
µs on one query in 27.

### 4.2 The rows' latency (`passes-after.csv`; plain binaries, alternating base and head; context)

| row, capacity | base p99 r1 / r2 | head p99 r1 / r2 | base p99.9 r1 / r2 | head p99.9 r1 / r2 |
|---|---|---|---|---|
| `term`, c64m | 0.132 / 0.124 | 0.131 / 0.114 | 0.158 / 0.150 | 0.143 / 0.129 |
| `term`, embedded | 0.134 / 0.130 | 0.122 / 0.129 | 0.164 / 0.160 | 0.138 / 0.147 |
| `and`, c64m | 0.328 / 0.355 | 0.338 / 0.350 | 0.378 / 0.451 | 0.400 / 0.382 |
| `and`, embedded | 0.341 / 0.346 | 0.325 / 0.344 | 0.376 / 0.401 | 0.367 / 0.380 |

`term`'s p99.9 falls by 15, 21, 26 and 13 µs in the four pairs, about what a pass added (§2); its p99 by 1, 10, 12
and 1 µs. `and` is its own heavy queries' as before (−16 to +10 µs, both signs). The eligible rows are in §4.4.

### 4.3 Criterion (`criterion-compare.csv`; means, base `t39-before` → head `t39-after`)

`search_top10/term` −4.0 %, `search_fixed_cost/term/current/execute` −3.7 %, `search_single_term_split/w3/collect`
−3.5 %, `w3/next` −1.1 %, `search_top10/or` −1.8 %, `search_relaxed/plain` −3.0 %, `l0` −1.7 %, `l5/recency` −4.6 %;
most `search_relaxed/` rows −0.4 to −3.1 %. Nine read slower with their intervals apart: `search_relaxed/l3/tiers`
+7.0 %, `l1` +2.0 %, `l4/tiers` +1.8 %, `facets/fill` +1.4 %, `search_top10/and` +1.3 %, `or50` +1.3 %,
`and_proximity` +1.1 %, `l3/two_letters` +1.0 % and `filters/last_resort` +0.7 % (`phrase` +0.3 % with its intervals
overlapping).

- **Alternating A/B** (base, head, base, head; `ab/table.csv`, and `ab2/table.csv` for the last two, run after the
  range review): `l3/tiers` +1.0 / −0.9 %, `l4/tiers` −2.7 / −0.3 %, `and` +0.1 / +0.6 %, `and_proximity` +0.1 /
  +0.5 %, `or50` +2.1 / −0.8 %, `l3/two_letters` +0.8 / −1.1 %, `filters/last_resort` −1.4 / −0.9 %: both signs or
  faster, no regression. Two still differ: `facets/fill` +3.9 / +7.0 % and `l1` +2.2 / +4.2 %.
- **Where the head's extra time is** (`regress/`, after the range review: `perf record` of both bench binaries on
  each row with `--profile-time 8`, base, head, base, head, each read over its last 7.5 s; `regress/*.diff.txt` the
  self shares side by side). Not in the cache: its symbols together are 1.39 / 1.50 % of `facets/fill` at the base
  (`get_item`, the map, `VecDeque::retain`, `touch`, the lock) and 1.27 / 1.35 % at the head (`touch`, the map,
  `Stream::block`, the lock), and `FacetCounter::add` 1.05 / 1.21 % against 1.20 / 1.16 %. The shares that grow are
  of code this change does not touch: `WordMatcher`'s methods 14.5–14.7 → 15.3 % (+0.7 points), `Postings::advance`
  7.7–7.8 → 8.3–8.4 % (+0.6), `Disjunction`'s 14.6–14.9 → 15.1 % (+0.4), `advance_to` 5.0–5.2 → 5.2–5.4 % (+0.2); on
  `l1`, `Postings::advance` 4.0–4.2 → 4.4–4.6 % (+0.4). Those functions are **the same size in both binaries**
  (`Postings::advance` 0x427 bytes, `Disjunction::advance` 0xc5a, `WordMatcher`'s `advance` and `next` 0x414 and
  0x71c, `advance_to` 0xb6; `regress/nm-hot.txt`) at other addresses: the same code, placed elsewhere.
- **What moved them** (`ab/nm-base.txt`, `nm-head.txt`): the cache's code changed size and where it is inlined
  (`State::touch` 0x11f → 0x16b bytes, `State::insert` 0x46a → 0xa8c, and the two `BlockCache::get_item` instances
  that were functions of their own at the base are inlined at the head), and with it the functions around it,
  `FacetCounter::add` among them (0xc48 → 0xbad, and its three other instances), which the cache's lookups are
  inlined into. The earlier text of this note said `FacetCounter::add` kept its size; it did not (corrected after the
  range review).
- **The same A/B with every function 64-byte aligned in both binaries** (context, `ab-align/table.csv`; it moves both
  binaries' code, so it is another placement, not the same one): head faster on both, `facets/fill` −3.0 / −2.9 %,
  `l1` −3.8 / −1.9 % (and `facets/fill/plain` −3.0 / −2.9 %, `l0` −2.6 / −1.0 %).

So `facets/fill` and `l1` are slower in the default build (+3.9 / +7.0 % and +2.2 / +4.2 %), and the time they lose
is in unchanged code of unchanged size that the change moved, not in the cache's work, which costs those rows no more
than before; with the functions aligned the head is the faster on both. No other `search_top10`, `search_relaxed` or
`search_single_term_split` row reads slower in an A/B.

### 4.4 The `benches/compare` rows

Two eligible runs at the head, `2026-12-04T0048-200k-a7ed4c25866b` and `2026-12-04T0104-200k-a7ed4c25866b`, and,
labelled context, two at the base alternating with them, `2026-12-04T0056-200k-e18bd82c85cd` and
`2026-12-04T0113-200k-e18bd82c85cd`: **`term` p99 0.116 and 0.115 ms against Tantivy's 0.130 and 0.126 (0.89x,
0.91x)**, the base 0.127 and 0.131 against 0.126 and 0.127 (1.01x, 1.03x); #161's head rows, 1.02x and 0.98x.
`sorted` p99 2.67x and 2.59x (base 3.09x, 3.14x), p50 0.432 / 0.431 ms against 0.485 / 0.492; `facet` p99 3.72x and
3.78x (base 4.26x, 4.25x), p50 0.645 / 0.643 against 0.725 / 0.731. The tables, the ranges and DECISION.md's reading
are in `docs/benchmarks/compare-2026-12-03-200k-after-15.2.39.md`.


## 5. Tests and mutations

The cache's twelve existing tests unchanged; two added (§3). The engine's whole suite with `test-hooks` passes (78 test
binaries, `tests/search_counters.rs` included). `tests/search_counters.rs::counters_on_the_200k_index` twice at each
head (`counters-base-r1.txt`, `-r2`, `counters-head-r1.txt`, `-r2`): every count equal, the µs columns masked.

Mutants (`mutations/summary.txt`, and `mutations2/summary.txt` for the two run after the range review; each checked to
change the file and to compile, the bytes restored after each). The
leaf asks that a compaction that never runs and one that drops a live entry fail a test; the list has no compaction,
so the first is mapped to what plays its part, removing an entry's old place in the order:

| mutant | what it breaks | tests that fail |
|---|---|---|
| `m1-hit-never-moves` | a hit never moves its entry (the order is never kept) | `evicts_the_least_recently_used_within_capacity`, `matches_a_least_recently_used_model` |
| `m2-moved-without-detach` | a hit is linked at the newest end without leaving its old place (the stale item left behind) | `evicts_…`, `a_lookup_does_bounded_work_…`, `matches_…` |
| `m3-evicts-the-newest` | eviction drops the newest, a live entry | `evicts_…`, `matches_…` |
| `m4-segment-evict-drops-all` | dropping a segment drops every segment's entries | `keeps_segments_apart_and_evicts_one`, `matches_…` |
| `m5-detach-breaks-a-link` | an unlink points a neighbour at the wrong entry | `a_lookup_does_bounded_work_…`, `matches_…` |
| `m6-replace-keeps-old-bytes` | a replaced item keeps its old bytes counted | `a_replaced_entry_gives_its_bytes_back`, `matches_…` |
| `m7-walks-every-slot` | each lookup walks every slot (a stall per lookup) | `a_lookup_does_bounded_work_…` |
| `m8-hashes-every-key-per-lookup` (after the range review) | each lookup looks every cached key up again (the old pass's work, per lookup) | `a_lookup_does_bounded_work_…` |
| `m5b-detach-breaks-a-link` (after the range review, m5 again) | as m5, with the model test now checking each back link and the newest end | `a_lookup_does_bounded_work_…`, `matches_…` |


## 6. What the leaf's [T] asked

- The pass's cycles per lookup before / after on the 200k `term` row: 108.7 / 104.5 (and 102.7 / 107.7 in the after
  chain) → 0; its longest single pass: 54.1–61.5 µs → none, a lookup's order work at most 5 slots (§2, §4.1).
- `search_top10`, `search_relaxed` and the block cache's tests do not regress (§4.3, §5).
- Two eligible `benches/compare` rows at the 200k tier carry `term`'s p99 before and after (§4.4).
