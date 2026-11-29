# Performance and quality batch 1: a mini-roadmap (proposal)

Status: **proposal, 2026-11-29**. Planning only: no engine code, SPEC.md or ROADMAP.md changes come with this
document. Once reviewed, its leaves are copied into ROADMAP.md under the sections named below, each as one GitHub
issue, and this file is kept as the batch's record.

## 1. Where the numbers come from, and what they are not

The first internal comparison run, `2026-11-29-200k-d731ea904878` (tier 200k, one desktop, persia at
`d731ea9` against Tantivy `=0.27.0`, `benches/compare`), is **ineligible** for a verdict under
`benches/compare/DECISION.md`: the governor was `schedutil`, and two repetition sets were disturbed and kept with
`--allow-noisy`. Its ratios are context for choosing where to look, not the "before" row. Leaf 15.2.8 below
produces that row; every exit criterion in this document is measured against it, and if the clean run moves a
ratio by more than its range, the order of the areas below is revisited before work starts on them.

What the ineligible run suggested (medians over 5 repetitions, warm rows):

| Row | persia / Tantivy, p99 | persia p50 | Tantivy p50 |
|---|---|---|---|
| `term` | 17.7x | 0.70 ms | 0.09 ms |
| `and` | 5.6x | 0.51 ms | 0.08 ms |
| `phrase` | 3.5x | 0.66 ms | 0.10 ms |
| `filtered` | 4.4x | 0.99 ms | 0.12 ms |
| `sorted` | 7.4x | 1.46 ms | 0.09 ms |
| `facet` | 9.7x | 1.73 ms | 0.14 ms |

Beside the rows: indexing 3.15x slower (Tantivy ran `min(cores, 8)` indexing threads, persia one); cold open
237 ms against 13 ms on an index of about 80 MB in 13 segments; nDCG@10 on the MS MARCO dev qrels 0.584 (persia
`fill10`) against 0.652 (Tantivy `or`), a 10.4% relative drop; the typo row's persia relaxed precision@10 0.105
against Tantivy fuzzy 0.365, with the answering level `drop_terms` on 194 of 200 queries and `fuzzy` on none; the
over-constrained row a clear persia win (precision@10 0.497 against 0.006).

Two readings of these numbers are already known to be design, not defects, and the plan treats them so:

- **`drop_terms` before `fuzzy` is SPEC §7.6's order.** L2 (`drop_terms`) runs before L4 (`fuzzy`), so a
  multi-term query with one misspelled word reaches `min_results` by dropping the word before any level tries to
  correct it. 194 of 200 is what the cascade is specified to do. Area 4 is therefore a proposal to change the
  cascade (SPEC change, ADR), not a fix.
- **`fill10` against `or` compares two different queries.** persia's user text is AND (SPEC §7.1.1) and relaxation
  ranks past it; Tantivy's `or` ranks every document holding any query word. Area 7 compares like with like
  first (Tantivy `and` is in the record: nDCG@10 0.140) before any ranking change.

Everything else in section 1 is a **hypothesis**. Nobody has profiled or read the code for these causes yet.
Each area below starts with an investigation leaf whose output is a written finding, and no fix leaf is opened
on a cause the finding did not name.

## 2. How the exits relate to DECISION.md

DECISION.md's go line is a p99 ratio of at most 2.0 on every core row at the 500k tier, and no-go at 5.0 or
worse on any. The exits below are what two weeks can reach, not that line: this batch aims to turn every
`no-go` row into `in-between` and to halve the fixed cost, after which the protocol runs again and DECISION.md
decides. So each exit names **both** p50 and p99: a p50-only exit would hide a tail problem, and `term`'s tail
(17.7x at p99 against 8.1x at p50) is the largest gap in the run.

## 3. Tooling this batch needs (manual, before leaf 15.2.9)

- `perf` is installed; `kernel.perf_event_paranoid` is 4, so `perf record` needs
  `sudo sysctl kernel.perf_event_paranoid=1` for the session (not persisted). `samply` is not installed; adding it
  is a new tool and needs the owner's yes. Flamegraphs come from `perf script` plus `inferno` or from `samply`;
  either is fine, the finding names which.
- The governor must be `performance` for every measured row (`sudo cpupower frequency-set -g performance`); the
  harness records it and marks anything else ineligible.
- Debug symbols in the harness's release profile (`debug = 1` or `line-tables-only` for the profiling runs only,
  never for the timed rows unless the timed rows are shown unchanged by it).

## 4. The leaves

Format: ROADMAP's. `(v1.0)` right after the id; `[T]` is the test expectation; **SPEC** and **Format** flags say
whether the leaf changes SPEC.md or the on-disk layout (the latter needs CLAUDE.md's four-step format discipline).
"Before/after" means two rows of `benches/compare` at the 200k tier on the same machine and pins, eligible, with
medians and ranges, recorded in the leaf's PR. Ids continue the sections they belong to: `15.2` (performance work
driven by profiles), `15.1` (harness), `8.2` and `8.4` (relaxation levels and quality), `10.1` (public API).
`10.1.70`, `15.1.7` to `15.1.12` already exist on the `bench/compare-harness` branch (merge it first; this plan
does not restate them).

### Area 0: clean baseline

- [ ] 15.2.8 (v1.0) The "before" row of performance batch 1: run `benches/compare` at the 200k tier with the
  governor `performance`, a quiet machine (no `--allow-noisy`), 5 measured repetitions, persia at the merge-base of
  the batch, and record the report as `docs/benchmarks/compare-<date>-before.md` with its results SHA-256. The
  500k tier runs too if the machine stays quiet (DECISION.md's decision tier), else the leaf says why not. Every
  exit below is read against this row. Depends on 15.1.12 (the MS MARCO licence decision) being recorded.
  [T] The report's eligibility block reads `eligible: true`; `compare verdict` prints a verdict, not `INELIGIBLE`.

### Area 1: fixed per-query cost (`term`, `and`)

Why first: `term` p50 at 0.70 ms with p99 at 2.3 ms on a 13-segment, 200k-document index, and `term` slower than
`and`, point at work that does not depend on the postings walked. Candidate places, **to check, not to assume**:
the facade's per-call work (`crates/persia/src/search.rs`: `lower`, the response assembly), snapshot acquisition
and `search_statistics` per call (`crates/persia-engine/src/stats.rs` says statistics are computed once per
snapshot; confirm the memtable view's part is not recomputed per query), the thread-pool dispatch of 13 views
through rayon for a query whose postings are short (`crates/persia-engine/src/db/exec.rs`; SPEC §7.3 lets the
caller choose the calling thread), the relaxation orchestration when L0 already has `min_results` hits
(`db/relaxed.rs` says one search runs then; confirm it builds no later step), the static-rank bound per view
(10.1.63 says a ranked collection pays about 2x on a term search), and allocation per query (15.2.2).

- [ ] 15.2.9 (v1.0) Profile `term` and `and` at the 200k tier: `perf record` of the harness's persia adapter on
  the two rows, warm, and a criterion microbench in `crates/persia-engine/benches/search.rs` of one `term` query
  over a 13-segment synthetic index on the calling thread and on the pool (`Threads::Current` against the default `Threads::Global`), with and
  without relaxation enabled, and of the facade's `Collection::search` against the engine's `search_with` on the
  same snapshot (the facade's overhead alone). Output: `docs/perf/2026-xx-term-and.md` naming the top five
  inclusive costs with percentages, which of the candidate places above they fall in, and the one or two fixes
  proposed. No code change. [T] The finding's microbench numbers are reproducible within their range on a second
  run; the report lists the perf command lines and symbol resolution.
- [ ] 15.2.10 (v1.0) Fix the largest fixed cost 15.2.9 names (one leaf per cause; this id is the first, 15.2.11
  the second if the finding names two). Each carries the microbench before/after and the `benches/compare` `term`
  and `and` rows before/after. Candidates the finding may name, none assumed: run few short views on the calling
  thread below a work threshold (SPEC §7.3 already allows the caller's choice; a threshold inside the engine is a
  SPEC §7.3 sentence, **SPEC** flag if so); skip the cascade's plan work when L0 reaches `min_results`; reuse the
  per-snapshot statistics across calls; trim the facade's per-call allocations. **Format**: no. [T] The microbench
  shows the cost gone or halved; `search_top10` and `search_relaxed/l0` do not regress; the differential suite
  against the reference model is unchanged.
- [ ] 15.2.7 (v1.0, existing) Re-measure `search_relaxed/l0`, `l0/compiled` and `l1` with a profile. It stays
  first in order inside this area because its profile is the same `perf` session as 15.2.9's; the two findings
  can share one document.

Exit for area 1: `term` and `and` p50 **and** p99 within 3x of Tantivy on the 15.2.8 machine, eligible run.

### Area 2: cold open

237 ms against 13 ms on about 80 MB. Candidate places, to check: `Segment::open` runs `check_sections` over
every section of every segment (`crates/persia-engine/src/segment/read.rs`), the manifest load and the WAL
pre-scan (SPEC §8.6, ROADMAP 10.4.8), FST and footer pinning (SPEC §10.6 says footers and FSTs are pinned on
open), the blob pack open, and the facade's `Db::open` steps (`crates/persia/src/db.rs`, `open_read_write`).
SPEC §16.2's target is an open under 100 ms for a 1 GB database, so 237 ms at 80 MB is far from it whatever the
cause.

- [ ] 15.2.12 (v1.0) Profile the cold open at the 200k tier: `perf record` of `Db::open` after a page-cache
  eviction, plus the existing `open` and `reopen` benches of `crates/persia-engine/benches/database.rs` and
  `read_only.rs` extended with a 13-segment, 80 MB fixture. Output: a finding that splits the open into its
  steps (superblock, manifest, per-segment section checks, FST pinning, WAL pre-scan and replay, pack open) with
  the time of each, and says which checks are what SPEC §8.6 and §5.3 require at open and which are eager by
  choice. No code change. [T] The step times in the finding sum to within 10% of the measured open.
- [ ] 15.2.13 (v1.0) Make the eager open work the finding marks "by choice" lazy or cheaper, one leaf per step
  (this id the first). A check moved from open to first read changes **when** a corrupted segment is reported
  (open against first query), which is a crash-safety and corruption-handling change: **SPEC** flag (§8.6, §5.3,
  §10.6 sentences on what open verifies), an ADR, and its own `code-reviewer` pass before the next leaf (CLAUDE.md's
  format and crash-safety exception). A lazy check must still turn corrupted bytes into `Error::Corrupt`, never a
  panic, on the first read that touches them. **Format**: no, unless the finding proposes a per-section checksum
  layout change (then the four steps). [T] The corruption tests of `segment::read` pass with the check at its new
  place (a damaged section is `Corrupt` at first read); `open` bench before/after; `benches/compare` cold-open row
  before/after.

Exit for area 2: cold open under 50 ms on the 200k index, with the corruption tests unchanged in what they
detect.

### Area 3: `sorted` and `facet`

7.4x and 9.7x at p99, 15x and 13x at p50. Candidate places, to check: `search/sort.rs` reads a column key per
hit through the segment's columns section (SPEC §5.2.1), `search/facet.rs` counts ordinals by walking `docs`
and reading the keyword column per document (its loop at the `SectionKind::Columns` read), the block cache's
part for column blocks (SPEC §10.6; 10.2.5's counters tell hits from misses), and whether a sorted query without
a text term still runs the BM25F scorer and the pruning bound.

- [ ] 15.2.14 (v1.0) Profile `sorted` and `facet` at the 200k tier (`perf record`, and the `keyword_ords_scan`,
  `keyword_ords_cursor`, `numeric_key_scan`, `numeric_key_cursor` and `facets/fill` benches of
  `crates/persia-engine/benches/keyword_columns.rs` and `search.rs` on a 13-segment fixture), reading
  `BlockCacheStats` before and after a row. Output: a finding naming where the column time goes (decode per
  document, cache misses, per-view merge, scoring that the sort does not need). No code change.
  [T] The finding's bench numbers reproduce within range on a second run.
- [ ] 15.2.15 (v1.0) Fix the largest column-path cost the finding names (one leaf per cause). Candidates, none
  assumed: decode a column block once per view and read keys from it; count facets per block of ordinals rather
  than per document; skip scoring when the sort has no score key and no `min_results` decision needs it (SPEC
  §7.4: the sort is total, so hits need no score; **SPEC** flag only if the response's `score` field changes).
  **Format**: no. [T] `facets/fill` and the column benches before/after; `benches/compare` `sorted` and `facet`
  rows before/after; the facet counts and sort order are byte-equal to the reference model's.

Exit for area 3: `sorted` and `facet` p50 and p99 within 3x.

### Area 4: the typo cascade (a SPEC change, decided by the harness)

The cascade drops a misspelled word (L2) before correcting it (L4), by design (SPEC §7.6). The proposal: a term
whose `df` is 0 in the snapshot is corrected before it is dropped. Two shapes to compare, both behind a flag
during the spike: (a) run L4 for the zero-`df` terms only, before L2, keeping the other terms exact; (b) in L2,
never count a zero-`df` term as droppable until L4 has tried it. The over-constrained row (precision@10 0.497
against Tantivy fuzzy 0.006) must not get worse: it is the cascade working as specified, and the reorder must
leave it alone.

- [ ] 8.2.17 (v1.0) Spike: correct a zero-`df` term before dropping it, behind a `RelaxOptions` flag that is not
  public (test-hooks only), shapes (a) and (b) above, measured on `benches/compare`'s `typo` and
  `overconstrained` rows and on the 8.4 quality suite. Output: a finding with precision@10, zero-result rate and
  the answering levels for each shape against the current cascade, and the latency of the `typo/relaxed` row (a
  fuzzy step runs an automaton over the FST; SPEC §7.6 caps expansions at 50). No public API, SPEC or ROADMAP
  change in the spike itself; the flag is removed or made the new order by 8.2.18. [T] The spike's rows are in
  the finding with the run id; the differential suite still passes with the flag off.
- [ ] 8.2.18 (v1.0) Decide the cascade order from 8.2.17. If a shape wins (typo precision@10 at least Tantivy
  fuzzy's, zero-result rate 0 kept, over-constrained precision not below the current cascade's): **SPEC** §7.6
  (the level table, `applied` order, the `corrected` field's semantics when correction precedes dropping, and
  cursor stability across pages, §7.4), an ADR, the reference model, the differential suite, the 8.4 quality
  suite, the `relaxation_demo` example and the relaxation guide. The cursor records the steps it built (SPEC
  §7.6), so a page opened under the old order and continued under the new is a compatibility question the ADR
  answers. If no shape wins, the negative result is recorded in the finding and in SPEC §7.6's rationale, and
  the flag is removed. **Format**: no (the cursor token is opaque, SPEC §7.4; if its encoding changes, the four
  steps). [T] With the new order, a one-typo query out of 200 on the harness answers at `fuzzy` with the source
  document in its top 10 at the finding's rate; the over-constrained row's precision is unchanged or better; every
  existing relaxation test passes or is updated with the SPEC change named in its diff.

Exit for area 4: typo precision@10 at or above Tantivy fuzzy on the 15.2.8 machine with the zero-result rate
still 0, or a recorded negative result.

### Area 5: indexing

3.15x slower against a Tantivy writer with up to 8 threads is not a like-for-like row. First the row, then the
profile.

- [ ] 15.1.13 (v1.0) A Tantivy single-thread indexing row in `benches/compare` (`Index::writer_with_num_threads(1,
  heap)`), reported beside the default row and named in the knob table of `EQUIVALENCE.md`; DECISION.md's rule 2
  reads the row the owner picks, in a new commit that says why (BENCHMARKS.md §3.5). [T] The report shows both
  Tantivy rows with their thread counts; `compare verdict` names the row it read.
- [ ] 15.2.16 (v1.0) Profile persia's bulk load at the 200k tier (`put_batch` then `commit` per batch, durability
  `Fsync`): `perf record` of the adapter's load, and the `put`, `put_buffered`, `append_batch_fsync`, `commit` and
  `finish` benches of `crates/persia-engine/benches/wal.rs`, `database.rs` and `segment.rs`. Output: a finding
  splitting a batch into analysis, memtable insert, WAL append and fsync, flush to segment, commit and sync, with
  the time of each, and the number of fsyncs per batch on each engine. No code change. [T] The step times sum to
  within 10% of the measured batch.
- [ ] 15.2.17 (v1.0) Fix the largest write-path cost the finding names, one leaf per cause, single writer thread
  only (multi-threaded indexing is out of this batch: it is a design of its own, SPEC §8.2 and §8.4, and gets a
  leaf when the finding shows the single thread is at its limit). Candidates, none assumed: fewer syncs per
  batch where SPEC §8.2.1 allows (the WAL is synced once per batch already; a flush and commit may sync more than
  once), analysis allocations, the memtable's per-term arena, the segment writer's block encoding. **Format**: no
  unless the finding says so. [T] Bench before/after; the `benches/compare` indexing row before/after against
  15.1.13's single-thread row; the crash tests (`put_crash`, `database_process`) unchanged.

Exit for area 5: indexing throughput within 2x of Tantivy at one thread each.

### Area 6: relevance (the 10%) and an explicit OR

- [ ] 8.4.7 (v1.0) Investigate the nDCG@10 gap on the MS MARCO 200k tier before changing any ranking: (1) persia
  AND against Tantivy `and` on the same qrels (both in the record: 0.528 `default` against 0.140); (2) the
  judged passages' offsets in the tier (the report notes tiers hold every judged passage, so values are above
  full-collection ones; check both engines see the same 200k); (3) the analyzer gap listed in `EQUIVALENCE.md`
  (Tantivy's `SimpleTokenizer` splits on non-alphanumerics, persia's `en@1` is UAX#29; Snowball against persia's
  stemmer; ASCII folding) by running both engines' analyzers over the 6,980 queries and counting differing token
  streams; (4) BM25F with one field against BM25 (SPEC §7.2: with one text field and the §6.2 defaults the two
  formulas should agree; show it on 100 queries' top-10 scores); (5) what `fill10`'s relaxation adds against a
  plain disjunction, per level. Output: a finding attributing the 10% to these five, with a number each.
  No code change. [T] The finding's per-cause numbers are from a named run id and reproduce within range.
- [ ] 10.1.70 (v1.0, existing on `bench/compare-harness`) A disjunction in the request API. This batch adds to
  its text: the form is decided with SPEC §7.1's impact written first (an `OR` operator in user text changes
  §7.1.1's "user text is AND"; a `should` list on the request leaves user text alone and adds to §7.1.4 and the
  request JSON), and `benches/compare`'s `or` row runs on persia once it lands, so DECISION.md's informational row
  gets a value. **SPEC** flag. [T] The `or` row has a persia value; the parser tests cover the chosen form; the
  differential suite covers `should` ranking against the reference model.
- [ ] 8.4.8 (v1.0) Ranking changes the 8.4.7 finding justifies, one leaf per cause, each with the 8.4 quality
  suite's nDCG@10 before/after and the harness relevance table before/after (`fill10`, `default`, and the `or`
  variant once 10.1.70 lands). Opened only for a cause 8.4.7 names with a number. **SPEC** flag if §7.2 or §7.6
  changes. [T] nDCG@10 on the 8.4 suite does not drop; the harness's relative drop is below the finding's
  attribution for that cause.

Exit for area 6: the 10% attributed with numbers; the `or` row has a persia value; no ranking change without its
finding.

## 5. Order, time-box and what to cut

About two weeks of one person's work, in this order (the investigation of an area can start while the previous
area's fix is in review, since the profiler session is cheap and the fixes are not):

| Day | Leaves | Why here |
|---|---|---|
| 1 | 15.2.8 | Nothing else is measurable before the eligible "before" row. |
| 2–4 | 15.2.9, 15.2.7, 15.2.10 (and 15.2.11) | The fixed cost is in every row, so it moves six ratios at once. |
| 5–6 | 15.2.12, 15.2.13 | A single path, probably few causes, and §16.2's open target is explicit. |
| 7–8 | 8.2.17, 8.2.18 | The largest product-level gap, and the decision needs the harness, which is now warm. |
| 9–10 | 15.2.14, 15.2.15 | Two rows, one column path. |
| 11–12 | 15.1.13, 15.2.16, 15.2.17 | Needs the harness row first; the write path is independent of the rest. |
| 13–14 | 8.4.7, then 10.1.70's SPEC text, 8.4.8 if justified | Investigation only is already useful; the API leaf has its own PR. |

Cut order if it runs long: **area 6 first** (8.4.8, then 10.1.70's implementation, keeping 8.4.7's finding since it
costs no code), **then area 5** (15.2.17; keep 15.1.13, which is a harness row, and 15.2.16, a finding), **then
area 3** (15.2.15). Areas 0, 1, 2 and 4 are not cut: they carry the two `no-go` rows DECISION.md names most often
(`term`, `and`), the open target, and the one product claim ("never zero results by default") the typo row
questions. If area 1's fix needs more than two leaves, the third waits for the next batch.

The batch ends with the DECISION.md protocol run again at the 200k and 500k tiers on the same machine and pins,
persia at the batch's final SHA (DECISION.md's "in-between" outcome text). That run is not a leaf of this batch:
it is the next decision.

## 6. Linked existing leaves (not duplicated)

| Leaf | Relation |
|---|---|
| 15.2.7 | Part of area 1's profile session; stays first in 15.2 as DECISION.md says. |
| 10.1.63 | Static rank pruning's loose bound; a candidate cause in area 1, confirmed or ruled out by 15.2.9. Not moved into this batch unless the finding names it. |
| 15.2.1 | SIMD bit-unpacking: out of this batch (a decode-path optimisation; nothing in the run points at decode yet). |
| 15.2.2 | Hot-path allocation audit: subsumed by 15.2.9 and 15.2.14's findings for the rows they profile; the leaf stays for the rest. |
| 15.2.5 | Disjunction default (MaxScore against block-max WAND): touched only if 10.1.70 lands and the `or` row is measured. |
| 15.1.5 | CI regression gate: the microbenches 15.2.9, 15.2.12, 15.2.14 and 15.2.16 add are its first stored baselines; the gate itself is not in this batch. |
| 15.1.6 | Judged proximity corpus: area 6's finding may use its documents; 7.3.5's proximity bonus stays off. |
| 15.1.7 to 15.1.12 | Harness follow-ups from the prep batch; 15.1.12 (MS MARCO licence decision) blocks 15.2.8. |
| 10.1.70 | Explicit OR; area 6 adds SPEC §7.1 impact text and the harness row. |
| 10.2.5, 10.2.8 | Block cache size and counters; 15.2.14 reads the counters, 10.2.8 (a refresh empties the cache) is unrelated to these rows. |

## 7. Format and SPEC flags, summarised

| Leaf | SPEC | Format | Own review before the next leaf |
|---|---|---|---|
| 15.2.10 / 15.2.11 | only if a calling-thread threshold enters §7.3 | no | no |
| 15.2.13 | yes (§8.6, §5.3, §10.6: what open verifies) | only if a checksum layout changes | **yes** (crash safety) |
| 15.2.15 | only if the response's `score` changes | no | no |
| 8.2.18 | yes (§7.6, §7.4 cursor) + ADR | only if the cursor encoding changes | **yes** (SPEC change) |
| 15.2.17 | only if §8.2.1's sync points change | no unless the finding says so | yes if it touches commit order |
| 10.1.70 | yes (§7.1) | no | no |
| 8.4.8 | if §7.2 or §7.6 changes | no | no |

## 8. Open questions for the owner

1. The exits say "within 3x" where DECISION.md says 2x. Is a batch whose exits are all met but whose next
   verdict is still `in-between` acceptable as planned, or should the exits be DECISION.md's 2x and the batch
   longer?
2. Area 4 changes SPEC §7.6's level order if the spike wins. Is the owner willing to change the cascade's
   documented order for a precision gain, given "never zero results by default" is the pillar and the
   over-constrained row already wins? Or should correction-before-dropping be an option, default off?
3. Area 2: may a corruption check move from open to first read at all? SPEC §8.6 and ADR history put
   corruption detection at open for a reason; the finding may show the time is elsewhere, but the question
   decides whether 15.2.13 can be opened.
4. Area 5: should DECISION.md's indexing rule read the single-thread Tantivy row or the default (up to 8
   threads)? It is a threshold change under BENCHMARKS.md §3.5 and needs its own commit with a reason.
5. Area 6: is explicit OR (10.1.70) wanted in v1.0 at all, or is it only a harness convenience? Its SPEC §7.1
   impact is the largest API change in this document.
6. Tooling: may `samply` be installed, or is `perf` plus `inferno` the profiler? May `perf_event_paranoid` be
   lowered for the sessions?
7. Who runs the 500k tier for 15.2.8, and is the desktop quiet enough for it (RAM 32 GB; the 200k run's
   peak RSS was under 400 MB per engine, so RAM is not the question, time is)?
8. Should the microbenches these findings add live in `crates/persia-engine/benches/` (built by `cargo bench`,
   in the weekly `bench.yml`) or in `benches/compare`'s workspace? The former is where 15.1.5's baselines will
   be read from.
