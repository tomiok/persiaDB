# Fix: what a mostly skipped list costs before its blocks are decoded (ROADMAP 15.2.38)

Status: re-measurement, fix and before/after, 2026-12-03. Internal, single desktop, not publishable (BENCHMARKS.md §1,
§12). Every number names its record, bench or run id and its file under
`docs/perf/data/2026-12-03-skip-entries-cache/` (its `README.md` names each file); nothing here is a product claim.
The leaf comes from `docs/perf/2026-12-03-decode-scalar.md` §2: since 15.2.33 block-max WAND skips 283 of `from`'s
324 blocks (term-00114, the 200k `term` row's p99 query), and the `decode` column of 15.2.34's method then held
mostly not decoding: `Postings::load_entries` (5.8–6.4 % of the query) and the block cache's per-access work
(6.4–7.0 %, `SipHash` alone 1.5–2.4 %).

**In one paragraph.** Measured again on `origin/main` `17931c0` before any code (§2), both parts are still there and
larger once every symbol of each path is counted: the skip entries' first read is 9.7–10.2 % of `from`'s cycles, about
300 cycles per entry over 324 entries, most of it the reader's calls and their results, not the checks; the block
cache is 7.3–8.3 %, 65.9 lookups per query at 1 120–1 180 cycles each, and a skipped block costs almost none of them
(the lookups follow the frames the query's cursors move to; by the call-graph samples, about a fifth of the
cache's time is the skip entries' looks, one per Skip block of each list). Two causes, two commits (§3): skip
entries read as runs (`a93d9b3`), every entry validated by the same function in the same order and an invalid one failing only the read that reaches it; and the cache's keys hashed by the engine's own hasher
(`d96ded1`). On `from`, per query, the entry path 95–100 K → 37–40 K cycles and the cache 74–78 K → 54–55 K; the
`decode` column 41.4 / 43.6 → 26.7 / 25.0 cycles per scored document (45.8 / 47.0 → 31.7 / 29.1 with the whole entry
path counted in it at both heads), `bound` 10.7 / 11.1 → 10.6 / 12.0. `search_single_term_split/w3/collect` −8.8 %,
`search_fixed_cost/term/current/execute` −13.7 %, `search_top10/term` −12.5 %; `search_top10/or` reads +2.0 and +2.6 %
in an alternating A/B, a code placement effect of three unchanged functions (−4.5 % with every function aligned in both
binaries, §4.3).
Two eligible `benches/compare` rows at the head read `term` p99 at **1.02x and 0.98x** Tantivy (0.131 and 0.126 ms),
where two same-session base rows read 2.14x and 2.06x: the row's tail was a stall the cheaper hash shortens, the
cache's stale-entry compaction rehashing its whole order on one query (§4.4, opened as 15.2.39)
(`docs/benchmarks/compare-2026-12-03-200k-after-15.2.38.md`).


## 1. Method

- **Machine**: the 15.2.8 machine, AMD Ryzen 5 3600 (6 cores, 12 threads), Linux 7.0.0-31, rustc 1.99.0. The profiling
  state was read back before and after every run and never changed (`machine-state.log`: 16:35:01 by hand at the
  session's start, then every build, counters run, criterion run, record, A/B round and compare run through
  18:39:58, all `12 performance`, `perf_event_paranoid 1`, `kptr_restrict 1`; the 1-minute load and the CPU
  temperatures at each read are in the log). The desktop's own processes ran all along.
- **Heads**: base = `origin/main` `17931c0` (#160 merged), built in a worktree with its own target directory, so its
  binaries stayed for the A/B (`binaries-base.sha256`); head = `d96ded1`, both causes (`binaries-head.sha256`). The range
  review's fix-up came after every measurement and changes a Skip block's read error (propagated by the run instead of
  read again), a constant, docs and tests: no path a measurement ran. Every
  cargo command ran through the session's serialized wrapper (`CARGO_BUILD_JOBS=2`, a `systemd-run` scope capped at
  16 GiB), one at a time; no cargo ran between a build and its measurements.
- **Index**: `profile-persia-t33-after`, the 200k index in the base's shape (six segments, 84 250 720 bytes, `from`'s
  views `16382+2013+2011+1969+2013+16847`; `perf-from.sh` refuses any other size).
- **Counters** (`tests/search_counters.rs::counters_on_the_200k_index`, release, `test-hooks`), twice at each head
  (`counters-base-r1.txt`, `-r2`; `counters-head-r1.txt`, `-r2`): every count of the `term` and `and` rows equal
  across the four and equal to 15.2.35's (`docs/perf/data/2026-12-03-decode-scalar/counters-*.txt`; the µs column
  masked); `from` 41 235 `df`, 324 blocks, 42 decoded, 283 skipped, 5 364 documents scored.
- **Profiles**: 15.2.34's method unchanged (`perf record -e cycles:u -F 4000 -D 500` of `adapter-persia profile
  --queries q/term-00114.jsonl --kinds term --passes 5000 --warmup-passes 5`, the event count divided by the sampled
  fraction of the timed passes and by 5 364; `scripts/perf-from.sh`, `derive.sh`, `classify.awk`), two records at each
  head right after its criterion run: `persia-base-term-00114-r1`, `-r2` (16:49:04–05), `persia-d96ded1-term-00114-r1`,
  `-r2` (17:28:42–43). As in 15.2.35, 5 000 passes of a 0.12–0.14 ms query leave a sampled fraction of 0.38–0.52 and
  3–6 K samples, so, labelled **context**, two longer records at each head (50 000 passes, 105–119 K samples,
  fraction 0.95): `…-r1-p50000`, `-r2-p50000`, taken right after the method's records.
- **The leaf's two groups** (`groups.csv`, `scripts/groups.sh`): per record, the self shares of the skip-entry path
  (`load_entries` and what it calls out of line: at the base `last_of_unread`, `Cursor::reader`, `Reader::read_u8`,
  `read_u32`, `read_u64`; at the head also `check_entry` and `push_entry`) and of the block cache (`State::touch`,
  `get_item`, the `HashMap` lookup, the stale-entry `retain`, `Mutex::lock_contended`, and at the base
  `Sip13Rounds::write` and `RandomState::hash_one`), times the record's cycles per query. `Cursor::reader` and the
  cache serve the decoded blocks too (42 against 324 entries); the cache's lookups per query are the adapter's own
  counters (`block_cache.hits` + `misses` over the timed passes, from each record's JSON).
- **Attribution** (context, `callgraph/`): who asks the cache for what. DWARF call graphs did not unwind past the
  leaf frame on these binaries (`…-cg-r1`, `-r2`, kept), so the base adapter was built again with frame pointers
  (`-C force-frame-pointers=yes`, its own target directory, `binaries-attribution.sha256`) and recorded with
  `--call-graph fp`, 30 000 passes, twice (`persia-base-term-00114-fp-r1`, `-r2`); `scripts/fold.sh` folds the stacks
  into inclusive shares and into the frames that asked the cache.
- **Microbenches** (`crates/persia-engine/benches/search.rs`): the base binary with `--save-baseline t38-before` over
  `search_single_term_split`, `search_fixed_cost/term/current/execute`, `search_top10/` and `search_relaxed/`
  (`criterion/criterion-before.log`, 16:42 to 16:49:03); the head binary over the same set with `--baseline
  t38-before` (`criterion/criterion-after.log`, to 17:28:42). The flagged row and the leaf's rows were then run
  alternately, base, head, base, head (`ab/`, 17:29 to 17:38:56), and again with both binaries rebuilt with every
  function 64-byte aligned (`ab-align/`, 17:44 to 17:53:33, `binaries-align.sha256`), each binary with its own
  `CRITERION_HOME`. Criterion defaults.
- **Mutation checks**: `scripts/mutate.sh`, the targeted tests of `tests/segment` (`sections::`) or of the cache's
  unit tests, the exact bytes restored after each (`mutations/summary.txt`).

## 2. The re-measurement on `origin/main`: what a skipped block costs

Shares of `from`'s cycles and cycles per query (`groups.csv`; the base's two records, then the two context records):

| group | r1 / r2 | context, 50 000 passes, r1 / r2 | cycles per query | per unit |
|---|---|---|---|---|
| the skip entries' first read (`load_entries` and its out-of-line calls) | 10.17 / 10.09 % | 9.65 / 9.73 % | 94.9 / 100.0 K; 100.3 / 98.0 K | about 300 per entry (324) |
| the block cache | 8.32 / 7.67 % | 7.43 / 7.34 % | 77.7 / 76.0 K; 77.3 / 73.9 K | 1 123–1 178 per lookup (65.9) |
| of it, `SipHash` (`Sip13Rounds::write` + `hash_one`) | 2.04 / 2.16 % | 1.96 / 1.92 % | | |
| of it, `Mutex::lock_contended` | 1.21 / 0.78 % | 0.81 / 0.85 % | | |

**The skip entries: what a skipped block needs read, and where the cycles go.** A block is skipped by its bound, so
every block the walk passes needs its entry read and validated first: on `from` all 324, one at a time, each through
`last_of_unread` → `load_entries` → `read_entry`. The checks are per entry by nature (SPEC §5.3.2: each entry's
offsets and last docid against the previous one's, its pairs against each other and the term's bounds); what was per
entry and need not be is the reading. The annotation of `load_entries` (`annotate/base-r1-p50000-load_entries.txt`)
puts 22 % of its samples on `result.rs:2178` (the `?` after each read, a `Result` written to the stack and read
back), 14 % on `postings.rs:682` (the entry's `Reader` built and copied) and 7 % on `parse_entry`'s pair loop
(lines 1183–1184), where no line of the checks reaches 2 % (`postings.rs:756`, the pairs against the term's bounds,
1.8 %). Around them, 12 out-of-line `Reader` calls per entry (`read_u32` five times, `read_u64` three, `read_u8` four), plus a
`Cursor::reader` per entry and three `try_reserve(1)` (2.5 % of the query, inclusive, in the frame-pointer
records). Per list, not per entry: whether the list has a Skip section, the entry's position (`skip_off + j · 48`, a
checked multiply and add), the look at the decoded Skip block, the reservation.

**The block cache: how many lookups a skipped block costs.** 65.9 lookups per query on every record of either head
(65.84–65.96, all hits, 72 entries held), for 324 blocks of which 283 are skipped: **almost none per skipped
block**. The frame-pointer records (`callgraph/persia-base-term-00114-fp-r1.fold.txt`, `-r2`) put the cache's samples
under five askers, in similar shares: the norms of scored documents outside the held norms block (`bounded_norm` →
`get_slow`, 2.0 % of the query), the skip entries' first read (1.7 %, one look per Skip block of each of the six
lists), `load_block` (1.6 %), `load_freqs` (1.4 %) and the page's ids (1.3 %, `id_of` → `record`). Each is a cursor
moving to another 16 KiB frame; none scales with the blocks skipped. What scales is the cost of each lookup,
1 120–1 180 cycles: the lock (contended: `from` runs on the shared pool's four threads, all through one mutex), the key
hashed by `SipHash` for the lookup and again for every item the stale-entry compaction keeps, the hit counter and the
`Arc` taken. The key needs no DoS-resistant hash: the engine makes every key (a segment instance from a process
counter, a section kind, a schema field id, a block index below the count of a block table validated at open), and a
crafted segment chooses only its own `0..n` indices, of which the map holds at most a capacity's worth.

**Fewer lookups per block** is therefore not a cause here (a skipped block takes none), and the lock's contention
(0.8–1.2 %) would need a sharded or lock-free cache, a structural change the profile does not justify on its own: not
opened. The two causes fixed are the entries' reading and the key's hash.

## 3. The fix

- **Skip entries read as runs** (`a93d9b3`, `Postings::load_run`). Where it can, `load_entries` reads a run: through
  the entry asked for and up to 32 past it, as many as lie whole in the Skip block holding the first, with one look at
  that block (`Cursor::shared_run`, the block's `Arc` and a range, so the entries are read while the iterator is
  updated) and one reservation; each entry's fields from its fixed 48 bytes (`entry_of`, no `Result` per field). Every
  entry is validated by `check_entry`, the part of `read_entry` after the parse, so both paths check the same rules in
  the same order with the same errors. An entry that fails is the read's error if it is at or before the one asked
  for; one past it ends the run before it, the entries before it kept: it fails only the read that reaches it, as
  before. The per-entry path is unchanged and still taken for 40-byte entries (segments written before `skip_pairs`),
  an entry across two Skip blocks or past the stream, and a failed reservation; each reads the entry or fails exactly
  as before. A Skip block that fails to read is the run's error (since the range review's fix-up; first it was read
  again by the per-entry path): a run loads its block only when the first entry lies whole in it, where the entry
  alone loads the same block and fails the same way. Read-ahead validates at most 32 entries (4 096 documents) a walk
  that stops early does not use.
- **The cache's own hasher** (`d96ded1`, `cache::KeyHasher`): the key's integers added and multiplied by an odd
  constant, the state folded, multiplied and folded again in `finish` (with the fold, consecutive block indices reach more than 2 400 of
  4 096 buckets and all 128 of `hashbrown`'s tags, the new test's bounds; context, not kept as data: a plain
  multiply-rotate tried first reached 2 004 buckets in the same test).
- `3cd283a` moves a type alias of `a93d9b3`'s test before its statements (`clippy::items_after_statements`).
- **No on-disk change; the same entries, bounds and errors.** `cargo test -p persia-engine --features test-hooks`
  passes unchanged (78 suites); the counters are identical (§1). New tests:
  `tests/segment/sections.rs::a_skip_entry_fails_only_the_reads_that_reach_it` (nine per-entry rules of SPEC §5.3.2,
  each broken in one entry of an 81-entry list written with 1 000-byte blocks, at 17 places: run starts, middles and
  ends, both sides of a Skip block's end, entries straddling two blocks, the last entry; a read that needs only earlier
  entries succeeds, `shallow_advance` and `advance` that reach it fail with its error and position, fresh or mid-walk)
  and, from the range review, `a_skip_entry_of_a_text_list_fails_only_the_reads_that_reach_it` (the rules a keyword
  list cannot break, on a text list with Positions and several pairs per block: the positions offsets out of order or
  past the lists, two pairs whose norms do not decrease, at the same 17 places; the first entry's offsets against the
  term's record at entry 0), and `cache::tests::the_key_hash_spreads_consecutive_blocks`.

## 4. Before / after

### 4.1 `from` (term-00114), per scored document (`cycles-per-query.csv`, `decode-whole.csv`; 15.2.34's method)

| record | cycles per query | per scored document | `score` | `heap` | `collect` | `decode` (per decoded block) | `decode`, the entry path whole | `bound` | `alloc` | `other` |
|---|---|---|---|---|---|---|---|---|---|---|
| base `17931c0`, `persia-base-term-00114-r1` / `-r2` | 0.93 / 0.99 M | 174.0 / 184.7 | 34.1 / 41.8 | 6.0 / 7.0 | 12.0 / 12.9 | **41.4 / 43.6** (5 285 / 5 574) | 45.8 / 47.0 | **10.7 / 11.1** | 16.5 / 15.5 | 10.0 / 9.8 |
| head `d96ded1`, `persia-d96ded1-term-00114-r1` / `-r2` | 0.87 / 0.85 M | 162.3 / 158.8 | 36.9 / 35.5 | 5.3 / 6.9 | 12.9 / 11.7 | **26.7 / 25.0** (3 405 / 3 193) | 31.7 / 29.1 | **10.6 / 12.0** | 15.8 / 15.8 | 10.2 / 13.4 |
| context: base, 50 000 passes, r1 / r2 | 1.04 / 1.01 M | 193.8 / 187.7 | 41.9 / 40.5 | 7.0 / 7.1 | 12.9 / 11.9 | 44.9 / 43.6 (5 736 / 5 564) | 49.3 / 48.0 | 12.5 / 12.0 | 16.7 / 16.3 | 10.6 / 11.0 |
| context: head, 50 000 passes, r1 / r2 | 0.94 / 0.92 M | 175.2 / 171.6 | 42.3 / 41.1 | 7.0 / 7.0 | 12.4 / 12.3 | 28.9 / 28.4 (3 696 / 3 624) | 33.7 / 32.7 | 11.5 / 12.0 | 16.5 / 15.4 | 10.7 / 10.3 |

`classify.awk` (15.2.34's, unchanged) puts `load_entries`, `Cursor` and the cache in `decode`, but leaves
`check_entry`, `push_entry`, `last_of_unread` and `Reader::read_u8` / `read_u32` / `read_u64` in `other`: the
`decode, the entry path whole` column adds those to `decode` at both heads, so the two compare. `bound`
(`field_blocks` and `shallow_advance` themselves) does not move: the entries' reading was never in it, and what the
bound reads per block is unchanged.

### 4.2 The leaf's two groups (`groups.csv`)

| records | the entry path, cycles per query | per entry (324) | the cache, cycles per query | lookups per query | per lookup |
|---|---|---|---|---|---|
| base: r1, r2, 50 000-pass r1, r2 | 94.9, 100.0, 100.3, 98.0 K | 293–310 | 77.7, 76.0, 77.3, 73.9 K | 65.9 | 1 123–1 178 |
| head: r1, r2, 50 000-pass r1, r2 | 38.9, 37.8, 40.3, 37.2 K | 115–124 | 55.3, 53.6, 54.0, 55.2 K | 65.9 | 812–839 |

Every head record is below every base record in both groups: the entry path by 60 %, the cache by 28 %, about
56–62 K and 19–23 K cycles of `from`'s 0.85–1.04 M (each head record against the base record of the same
kind and number).

### 4.3 Criterion (means; `criterion/criterion-before.log` at `17931c0` against `criterion/criterion-after.log` at `d96ded1`; the alternating A/B, `ab/`; context, the same A/B with every function 64-byte aligned, `ab-align/`)

| bench | before | after | criterion's change | A/B r1: base / head | A/B r2: base / head | aligned A/B r1 / r2: base / head |
|---|---|---|---|---|---|---|
| `search_single_term_split/w3/next` | 178.24 µs | 172.33 | −4.0 % | 177.99 / 171.01 | 179.77 / 173.50 | 182.31 / 173.95; 181.70 / 173.49 |
| `search_single_term_split/w3/collect` | 105.64 | 96.71 | **−8.8 %** | 105.69 / 96.42 | 105.49 / 95.62 | 107.24 / 97.28; 106.67 / 96.96 |
| `search_single_term_split/w100/collect`, `w199/collect` | 73.20, 15.04 | 67.56, 12.21 | −7.8 %, −18.5 % | | | |
| `search_fixed_cost/term/current/execute` | 75.76 | 65.21 | **−13.7 %** | 74.93 / 66.02 | 75.95 / 66.15 | 76.97 / 66.33; 77.09 / 66.46 |
| `search_top10/term` | 33.77 | 29.59 | **−12.5 %** | 32.89 / 29.14 | 33.27 / 29.05 | 33.45 / 28.98; 33.65 / 29.21 |
| `search_top10/and` | 391.58 | 361.37 | −6.7 % | 376.16 / 355.70 | 373.56 / 362.98 | 376.42 / 372.95; 382.26 / 369.37 |
| `search_top10/or` | 670.03 | 714.46 | **+6.9 % (flagged)** | 666.89 / 680.21 | 665.00 / 682.18 | 732.07 / 694.23; 725.92 / 693.61 |

- **No `search_single_term_split` row is slower** (every one of the 12 rows −1.4 to −19.8 %; `w100/next` −1.4 %
  "within noise"). `search_top10` is faster but on `or`; `search_relaxed`: 18 of its 21 rows faster, 2 within noise
  (`l3/two_letters`, `facets/top`), 1 unchanged (`l4/tiers` +0.2 %).
- **`search_top10/or`**, the only flagged row: +6.9 % in the after run, +2.0 % and +2.6 % run alternately. Its
  profile at each head (`or/base.self.txt`, `or/head.self.txt`, `perf record` of `--profile-time 8`) puts the
  difference in three functions this change does not touch: `Postings::advance` 5.14 → 6.01 %, `advance_to`
  (`persia-format`) 4.71 → 5.60 %, `WordMatcher::advance` 4.00 → 4.47 %, whose code is the same at both heads
  (`nm`: 0x427, 0xb6 and 0x596 bytes) at other addresses; the skip entries and the cache cost the `or` search less at
  the head (`load_entries` 0.67 → 0.20 %, `SipHash` 0.36 → 0 %). With every function 64-byte aligned in both
  binaries (context), the head reads 694.2 and 693.6 µs against the base's 732.1 and 725.9, **−4.5 %**, and the
  base's own `or` moves from 666 to 732 µs with its layout alone. So the default build's +2–2.6 % is where the linker
  placed unchanged code, not work the change adds; the leaf's rows (`search_single_term_split`, `search_top10/term`,
  `and`) are faster in every round of both A/Bs.

### 4.4 The `benches/compare` rows

Two eligible runs at the head, `2026-12-03T2100-200k-d96ded1f57a3` and `2026-12-03T2119-200k-d96ded1f57a3`, and,
labelled context, two at the base alternating with them, `2026-12-03T2108-200k-17931c039c02` and
`2026-12-03T2128-200k-17931c039c02`: `term` p99 0.131 and 0.126 ms against Tantivy's 0.128 and 0.128 (**1.02x,
0.98x**), the base 0.269 and 0.257 against 0.126 and 0.125 (2.14x, 2.06x); #160's head rows of the afternoon, 0.248
and 0.248 (1.94x). `term` p50 0.069 on both sides; `and` p99 −6 to −7 %. The tables, the ranges and DECISION.md's
reading are in `docs/benchmarks/compare-2026-12-03-200k-after-15.2.38.md`.

**Why the p99 halves when `from` moves by 8–10 %.** The row's p99 was not `from`'s cost. `State::compact` drops the
cache's stale order entries in one pass once they outnumber the live ones twice over, looking every queued key up
again. With `from` alone 72 blocks are cached and the pass is small; over the whole row the cache holds 1 488 blocks
(`termrow/*.json`), so the pass runs about every 1 550 lookups and walks about 3 040 keys at once. Measured outside the
harness on the same index (context, `termrow/`; `adapter-persia profile` over the row's 200 queries):

- the row's latency, base and head alternating, 20 passes each: p99 **0.211 / 0.201 ms at the base, 0.134 / 0.132 at
  the head**, p50 0.071 / 0.068 against 0.067 / 0.064 (`base-r1.json`, `head-r1.json`, `base-r2.json`, `head-r2.json`);
- a record of each over 100 passes (`base.self.txt`, `head.self.txt`): at the base `Sip13Rounds::write` 2.40 % and
  `hash_one` 1.59 % of the row's cycles, `VecDeque::retain` 1.49 %; at the head no `SipHash`, `retain` 1.38 %;
- the frame-pointer base adapter over the same 100 passes (`base-fp.fold.txt`): 2.69 % of the cycles under
  `compact`, 1.72 % of them hashing; with 1 129 965 lookups, about 730 passes of about 340 K cycles each, **80–90 µs on
  one query in 27 or so**, 3–4 % of the row's queries: enough to set its p99, and about the 75 µs between the base's
  p99 and the head's in the 100-pass records (0.223 against 0.148).

The engine's own hasher makes each pass several times cheaper; the pass itself, a stall of one query that grows with
the cache's entries, is still there (`retain` 1.38 % of the row at the head): **opened as ROADMAP 15.2.39**.


## 5. Tests, mutations, and one mislabeled step

- **Mutations** (`mutations/summary.txt`; `scripts/mutate.sh`):
  - m1, a run that returns an entry's error even past the entry asked for (eager): fails
    `a_skip_entry_fails_only_the_reads_that_reach_it` alone; the earlier corruption tests cannot tell an eager error
    from a late one, which is why the new test exists.
  - m2, a run that validates only its first entry (a moved check), and m3, a run that validates none: fail the new
    test and `sections::postings_and_skip_rules`.
  - m4, the keyword-norm rule removed from the shared checks (a weakened check): fails both.
  - h1, a constant key hash, and h2, a hash that ignores the key's words: fail
    `the_key_hash_spreads_consecutive_blocks` (the map's behaviour tests pass with any hash, as they should).
  - After the range review's fix-up, m1–m4 again (each also fails the new text-list test but m4, a keyword rule) and
    three the keyword list cannot see (`scripts/mutate2.sh`, `scripts/mutate3.sh`): m5, the positions offsets'
    growth rule removed, fails `a_skip_entry_of_a_text_list_fails_only_the_reads_that_reach_it` alone; m6, the first
    entry's offsets rule removed, and m7, the norm half of the pairs' order rule removed, fail it and
    `postings_and_skip_rules`. m6's and m7's first attempts tested nothing (a `sed` that did not apply, a replacement
    that did not compile; both in `summary.txt`) and were run again.
- **One mislabeled step, recovered.** `after.sh` was written from `before.sh` by substitution, and the substitution
  replaced the adapter's path before the record's tag, so the head's two method records ran as
  `persia-base-term-00114-r1` and `-r2` (17:28:42–43, the head's binary, `after.out`) and overwrote the base records'
  JSON and reports of that name. `perf record` kept the overwritten records as `.data.old`; they were moved back,
  their reports regenerated (event counts equal to `cycles-per-query.csv`'s lines of 16:49), and the head's renamed
  `persia-d96ded1-…`. The base's two JSON files are lost: their lookup counts, read at 16:50 before the overwrite, are
  in `lookups-transcribed.csv`, and their `mean_ms` in `cycles-per-query.csv`.

## 6. What the leaf's [T] asked, and what is left

- The `from` record's `decode` and `bound` columns before/after, two records each: `decode` 41.4 / 43.6 → 26.7 / 25.0
  (31.7 / 29.1 with the whole entry path counted at both heads, from 45.8 / 47.0), `bound` 10.7 / 11.1 → 10.6 / 12.0
  (§4.1). `search_single_term_split` and `search_top10` do not regress but for `search_top10/or`'s code placement
  (§4.3). The corruption tests of the skip entries unchanged (`sections::postings_and_skip_rules`, the golden and
  database fixture tests), two added.
- **Opened, ROADMAP 15.2.39** (v1.0): the cache's stale-entry compaction, one pass over the whole order on one query
  (§4.4): cheaper since `d96ded1`, still 1.38 % of the `term` row's cycles at the head and a stall that grows with the
  entries cached.
- **Not opened**: the cache lock's contention (0.7–1.2 % of `from`, §2) and the other lookups' frames (each a cursor
  changing frames, about 66 per query): a sharded cache is a structural change the profile does not justify alone.
