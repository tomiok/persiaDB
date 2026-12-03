# Fix: a tight per-block bound for block-max WAND, the skip entry's bounding pairs (ROADMAP 15.2.33)

Status: fix with before/after measurements, 2026-12-02. Internal, single desktop, not publishable (BENCHMARKS.md §1,
§12). Every number names its run, bench or record id and its file under `docs/perf/data/2026-12-02-skip-pairs/` (its
`README.md` names each file); nothing here is a product claim. The finding this fixes is
`docs/perf/2026-12-02-term-p99.md` §5 (the measurement half of 15.2.30): persia's skip entry bounded a block by
`max_tf` and `min_norm` taken from different documents, so on the `term` row's long lists the bound sat above every
document's real score and block-max WAND skipped 493 of the row's 7 995 blocks where the block's best document's own
score would have let the final thresholds skip 4 647; on `from` persia scored 39 734 documents where Tantivy scores
14 889 at the same thresholds.

**The fix in one paragraph.** The skip entry stores up to four `(tf, norm)` pairs that together *cover* every
document of the block (a pair covers a document whose frequency is at most its `tf` and whose norm byte is at least
its `norm`): the block's frontier, the documents' pairs no other covers, merged into four groups when longer. The
score is monotonic in the frequency and antitone in the norm byte, in floating point as in exact arithmetic, so the
largest of the pairs' scores is an upper bound of every document's score under any later statistics, bit for bit,
with no margin: the argument the one loose pair relied on, now tight (the bound is the score a document of the block
has whenever the frontier fits). SPEC §5.3.2, §7.2, §7.3 and §15, ADR-0071, `incompat_flags` bit 0 `skip_pairs`;
the old 40-byte entries still read. The design was measured before it was decided (§2): the convex-hull alternative
(the true block maximum under any normalization) needs a floating-point margin that forfeits the exact ties, 5 % of
the skippable blocks, and exact rational arithmetic in the writer and in verify: with the margin it skips 4 416
blocks at three pairs, 210 fewer than the chosen scheme's 4 626 (without it, 4 646: 20 more).

**What it bought.** On the 200k `term` row (`tests/search_counters.rs`, two runs at each head, fresh six-segment
indexes) block-max WAND now skips 5 164 blocks where it skipped 464, and scores 322 361 documents where it scored
900 124; on `from` it scores 5 364 where it scored 40 246 (Tantivy: 14 889 at the same thresholds, §4). The walk
rows and the term rows of the microbenches are faster; the single-term block path and the matchers' setup cost a few
per cent more (§5). The `benches/compare` rows are §7 and `docs/benchmarks/compare-2026-12-03-200k-after-15.2.33.md`.

## 1. Method

- **Machine**: the 15.2.8 machine, AMD Ryzen 5 3600 (6 cores, 12 threads), governor `performance` on every CPU,
  `kernel.perf_event_paranoid` 1, `kptr_restrict` 1, read back before and after every run and never changed
  (`machine-state.log`: 18:48:32 by hand at the session's start, then 18:57:07 and every run's before/after read,
  all `12 performance`, `1`, `1`; the 1-minute load and the CPU temperatures at each read are in the log). Linux
  7.0.0-31, rustc 1.99.0. The desktop's own processes ran all along.
- **Heads**: before = `origin/main` `3bb1caf` (15.2.34 merged, #158), the branch base; after = `8d4cb32`, the
  branch head: the format change `cac1334`, its review fix-up `a5889d6`, and three commits that took the pairs off
  the walk's hot path (`99d681f`, `ffb66c2`, `8d4cb32`, §5). The intermediate heads' runs are kept and named as such.
  Every cargo command ran through the session's serialized wrapper (`CARGO_BUILD_JOBS=2`, a `systemd-run`
  scope capped at 16 GiB), one at a time.
- **Indexes**: the format changed, so each head got its own 200k profile index, built fresh by `adapter-persia trial`
  with `correctness_only: true` from the pinned corpus (`corpus.jsonl` SHA-256 `81f6893…`, 200 000 documents, six
  segments): `profile-persia-t33-base` at `3bb1caf` (`trial-persia-t33-base.config.json`, 83 936 232 bytes) and
  `profile-persia-t33-after`, rebuilt at each after head (`trial-persia-t33-after.config.json`) until it had the
  base's shape (84 250 720 bytes at the head): the tiered policy's merges land at the close in one of two six-segment
  shapes (84 MB, the base's view order, and 95 MB, another), or at 13 segments, depending on timing, and the counters
  depend on the view order through the threshold the views share (SPEC §7.3). The other shapes' counters are kept as
  context (`counters-after-13seg-*`, `counters-after-8d4cb32-shapeB-*`). The base index's view order
  differs from the finding's `profile-persia-t30` (`16382+2013+2011+1969+2013+16847` against
  `16382+2013+16847+2011+1969+2013` for `from`), so its counters differ a little from the finding's (§3); the before
  here is this index's.
- **Counters**: `tests/search_counters.rs::counters_on_the_200k_index` (release, `test-hooks`) on each index, twice
  (`counters-before-r1.txt`, `-r2`; `counters-after-r1.txt`, `-r2`): per `term` query its `df`, blocks, decoded,
  `skipped actual` (block-max WAND's running threshold), `skipped ideal` (the stored bound against each view's final
  threshold), `docs scored`, and `skipped ideal, tight bound` (the block's best document's own score against the
  same thresholds).
- **The design probe** (§2): a temporary test over the base index (`scripts/hull_probe.rs.txt`, run as
  `hull-probe-base.txt`): per block of the `term` row's lists in the views with a threshold, the block's `(tf, len)`
  points, the size of their lower convex hull and of their frontier, and the blocks each view's final threshold
  would skip under the stored bound, the tight-ideal bound, and K-pair entries of both schemes for K = 1..6.
- **Microbenches** (`crates/persia-engine/benches/search.rs`): the bench binary built at `3bb1caf` ran
  `--save-baseline t33-before` over `search_single_term_split`, `search_fixed_cost/term/current/execute`,
  `search_top10/` and `search_relaxed/` (`criterion/criterion-before.log`, 19:00:06 to 19:07:26); the after binary
  ran the same set `--baseline t33-before` (`criterion/criterion-after.log` at `8d4cb32`; the intermediate heads'
  `criterion-after-a5889d6.log`, `-99d681f.log`, `-ffb66c2.log`), and the base binary, rebuilt in a worktree, ran
  alternately with each head's on the rows that moved (`ab/` to `ab4/`, `quick-exp*/`, §5). Criterion defaults (3 s warm-up, 5 s,
  100 samples). No cargo ran between a build and its benches.
- **Compare rows**: `benches/compare run --tier 200k --engines persia,tantivy` at the after head, twice, the eligible
  protocol (README "Run protocol": no `--allow-noisy`, 5 measured repetitions, quiet machine), each run with its own
  `--results` directory (ROADMAP 15.2.36: two runs the same day at one commit share an id), then copied beside the
  pinned results as `<id>-run1` and `-run2` (`docs/benchmarks/compare-2026-12-03-200k-after-15.2.33.md`).
- **The bound's own effect** (§7): the head's `adapter-persia profile` on the base index (40-byte entries, which the
  head reads as the old one-pair bound) and on the head's index, the whole `term` row (200 × 20 passes) and `from`
  alone (200 passes), alternating, two rounds (`bound-ab/`). Context numbers, never a measured row.

## 2. The design, measured before it was decided (the probe, `hull-probe-base.txt`)

Over the `term` row's 200 queries, 7 887 blocks lay in views with a final threshold (108 more in views with fewer
than ten hits, which skip nothing); 6 831 of them full. Per block:

| | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8+ |
|---|---|---|---|---|---|---|---|---|
| convex hull vertices (the documents best under *some* normalization) | 3 264 | 3 767 | 813 | 38 | 5 | 0 | 0 | 0 |
| frontier size (the documents no other covers) | 83 | 1 000 | 2 748 | 2 586 | 1 049 | 316 | 84 | 21 |
| distinct frequencies | 50 | 594 | 1 747 | 2 548 | 1 517 | 703 | 417 | 311 |

Blocks the views' final thresholds would skip, by bound (the tight ideal, a block's best document's own score, is
4 647; the stored `(max_tf, min_norm)` pair 293):

| pairs stored K | 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|---|
| hull scheme (vertices kept exact, the rest merged by line dominance), no margin | 3 839 | 4 584 | 4 646 | 4 647 | 4 647 | 4 647 |
| hull scheme with the `2^-40` margin floating point needs (K = 3) | | | 4 416 | | | |
| frontier scheme (pairs covering by dominance, merged by the max-min DP) | 293 | 2 661 | 4 280 | 4 626 | 4 646 | 4 647 |
| blocks whose frontier-scheme bound equals the best document's score, bit for bit | 83 | 2 125 | 5 729 | 7 544 | 7 851 | 7 883 |

The hull scheme's exact ties, blocks whose bound equals the threshold, are 230 of its 4 646 at K = 3 (5 %): a margin
loses them all. The block's best document under the collection's average length differs from the best under the
segment's own on 12 blocks of 7 887. On `from` (term-00114, 324 blocks, 318 full): hull sizes 120 / 157 / 46 / 1,
frontier sizes 0 / 14 / 80 / 169 / 59 / 2; stored 8, tight 279, frontier K = 4 279 (exact on 308 of 324 blocks).
Hence ADR-0071: four pairs covering by dominance, a 48-byte entry, no margin.

## 3. Before: the counters on the base index (`counters-before-r1.txt`, `-r2`, identical counts)

| | df | blocks | decoded | skipped actual | skipped ideal (stored) | docs scored | heap kept | tight ideal |
|---|---|---|---|---|---|---|---|---|
| `term` row (200 queries, sums) | 935 677 | 7 995 | 7 567 | 464 | 293 | 900 124 | 42 567 | 4 647 |
| `from` (term-00114) | 41 235 | 324 | 316 | 8 | 8 | 40 246 | 405 | 279 |

(The finding's run on `profile-persia-t30`, `docs/perf/data/2026-12-02-term-p99/counters-persia-r4.txt`: 493, 293,
899 400 and 12, 8, 39 734; the view order differs, §1.)

## 4. After: the counters on the head's index (`counters-after-r1.txt`, `-r2`, identical counts)

Head `8d4cb32`, index `profile-persia-t33-after` (six segments, the base's view order, 84 250 720 bytes,
`bound-ab.out`). The heads `a5889d6`, `99d681f` and `ffb66c2` gave the same counts on every query on an index of the
same shape (`counters-after-a5889d6-r1.txt`, `-99d681f-r1.txt`, `-ffb66c2-r1.txt`): their later commits change where
the bounds live, not which documents are scored.

| | blocks | decoded | skipped actual | skipped ideal (stored) | docs scored | heap kept | tight ideal |
|---|---|---|---|---|---|---|---|
| `term` row, before (§3) | 7 995 | 7 567 | 464 | 293 | 900 124 | 42 567 | 4 647 |
| `term` row, after | 7 995 | 2 946 | 5 164 | 4 626 | 322 361 | 33 409 | 4 647 |
| `from`, before | 324 | 316 | 8 | 8 | 40 246 | 405 | 279 |
| `from`, after | 324 | 42 | 283 | 279 | 5 364 | 204 | 279 |

- **The stored bound is now the tight one** wherever the frontier fits: `skipped ideal` 4 626 of the tight ideal's
  4 647, the probe's K = 4 number (§2), and on `from` 279 of 279.
- **`skipped actual` passes the per-view ideal** (5 164 against 4 626): the ideal applies each view's own final
  10th score, while the search shares the `k`-th best score across views (SPEC §7.3), so a later view skips blocks
  with a threshold above its own. The same holds before (464 against 293).
- **`docs scored` fell by 64 %** (900 124 to 322 361), to 34.5 % of the row's `df` of 935 677, against Tantivy's 61.5 % on
  its own index (`docs/perf/2026-12-02-term-p99.md` §2: 577 240 of 938 456). On `from` persia now scores 5 364, below
  Tantivy's 14 889: four pairs bound a block tighter than Tantivy's one pair under its own statistics, at the cost of
  8 more bytes per block, and stay a bound under any statistics.
- **The `and` row is unchanged** (12 638 documents scored before and after, 13 201 and 13 200 blocks decoded): a
  conjunction's matches are few and its pruning is block-max AND over the clauses' sums, where the pairs change little
  at these thresholds.
- **Context, not the comparison:** the 13-segment build at `a5889d6` (`counters-after-13seg-r1.txt`, labelled
  context) scores 362 887 documents on the row and 5 584 on `from`.

## 5. The microbenches: a first after run, what it showed, and the head (criterion; interleaved A/B runs)

**The first after run regressed the walk.** At `a5889d6` (the format change and its review fix-up) the term rows
halved but the rows that walk postings document by document were slower than the base: `search_single_term_split/
w3/next` +22.3 %, `search_top10/and` +9.3 %, `phrase` +7.7 %, `search_relaxed/l0` +10.0 %, `l2` +15.7 %,
`facets/deep` +16.6 % (`criterion/criterion-after-a5889d6.log`, against `t33-before`). The CPU runs hot on this
desktop (87–93 °C at the end of a criterion run, `machine-state.log`), so the base binary was rebuilt in a worktree
at `3bb1caf` (its SHA-256 equals the before binary's, `binaries-ab.sha256`: the A/B runs exactly the baseline's code)
and run alternately with the head's, two rounds each (`ab/` to `ab4/`): the slowdowns held in every round, so they
were the code. Five changes took them out, each measured the same way (`quick-exp*/`, `ab2/`, `ab3/`):

- the skip entry the walk reads kept at 32 bytes, its pairs and `min_norm` beside it (`advance` copied a 64-byte
  entry per document to read its last docid): `w3/next` +22 % to +12 % (`ab/`);
- each field's block addend bound cached by the block's last docid, `BlockMax` with its pair count, a per-block
  `min_norm` for the phrase's norm check without building the bounds: `relaxed/l2` +12 % to +8 %, `phrase` +6 % to
  +5 % (`ab2/`);
- the path of `last_of` for an unread entry `#[cold]` and out of line (inlined, it slowed the walk's loop): `w3/next`
  185 µs against the base's 197, `and` and `phrase` below the base (`quick-expE/`);
- the run's pairs check as an OR-ed flag instead of a running maximum (a serial floating-point chain per document):
  `w3/collect` +7 % to +2 % (`quick-expF/`);
- the pairs corruption error built out of line (`#[cold]`): `next_score`, the per-document path of a single term,
  +16 % to +1–3 % (`ab3/` against `quick-expG1/`; moving `block_of`'s refill out of line as well put `and` 2 % above
  the base, where G1 left it 5 % below, `quick-expG/`, and was not kept).

**The head against the base** (`criterion/criterion-after.log` at `8d4cb32` against `t33-before` from
`criterion/criterion-before.log`: criterion's means and its change estimate, low / middle / high):

| bench | before | after | change |
|---|---|---|---|
| `search_top10/term` | 74.042µs | 34.869µs | −52.979% −52.682% −52.329% |
| `search_top10/and` | 400.53µs | 380.61µs | −5.3281% −4.9816% −4.5416% |
| `search_top10/or` | 1.1329ms | 675.71µs | −40.421% −40.307% −40.167% |
| `search_top10/or50` | 23.558ms | 21.504ms | −8.8508% −8.7169% −8.5792% |
| `search_top10/phrase` | 643.16µs | 606.82µs | −5.9496% −5.6688% −5.3898% |
| `search_top10/and_proximity` | 481.47µs | 465.03µs | −4.3496% −4.1616% −3.9707% |
| `search_relaxed/plain` | 426.42µs | 400.10µs | −7.8057% −6.7995% −6.0465% |
| `search_relaxed/l0` | 425.91µs | 406.26µs | −5.2572% −5.0130% −4.7698% |
| `search_relaxed/off` | 422.12µs | 405.16µs | −4.2995% −4.0129% −3.7545% |
| `search_relaxed/l2` | 1.3315ms | 1.2986ms | −2.7490% −2.3997% −2.0433% |
| `search_relaxed/l2_every_step` | 11.601ms | 11.815ms | +1.5419% +1.8452% +2.1129% |
| `search_relaxed/l1` | 850.22µs | 831.32µs | −2.3709% −2.0329% −1.5240% |
| `search_relaxed/l3` | 25.264µs | 25.899µs | +2.9214% +3.4000% +4.0755% |
| `search_relaxed/l4` | 2.5967ms | 2.4979ms | −3.9986% −3.8041% −3.6374% |
| `search_relaxed/l5/recency` | 17.193µs | 16.891µs | −1.8954% −1.7053% −1.5227% |
| `search_relaxed/l5/static_rank` | 831.99µs | 817.67µs | −2.7519% −2.1178% −1.6015% |
| `search_relaxed/l3/tiers` | 74.784µs | 75.399µs | +0.6199% +0.8101% +0.9903% |
| `search_relaxed/l4/tiers` | 354.16µs | 353.99µs | −0.6983% −0.0772% +0.5561% |
| `search_relaxed/l3/two_letters` | 14.728ms | 14.448ms | −2.1047% −1.9029% −1.6992% |
| `search_relaxed/filters/never` | 272.05µs | 281.74µs | +3.0634% +3.5480% +3.9177% |
| `search_relaxed/filters/last_resort` | 727.66µs | 699.58µs | −3.5522% −3.0315% −2.5797% |
| `search_relaxed/l0/compiled` | 426.04µs | 406.07µs | −4.8438% −4.6535% −4.4798% |
| `search_relaxed/l0/compiled_synonyms` | 440.30µs | 423.70µs | −3.6039% −3.3306% −3.0648% |
| `search_relaxed/facets/top` | 11.528ms | 11.824ms | +2.2407% +2.5713% +2.9547% |
| `search_relaxed/facets/deep` | 1.2692ms | 1.2356ms | −2.6191% −2.2070% −1.5692% |
| `search_relaxed/facets/fill` | 12.505ms | 12.500ms | −0.2600% −0.0425% +0.2653% |
| `search_relaxed/facets/fill/plain` | 1.3259ms | 1.2885ms | −2.7890% −2.6019% −2.3779% |
| `search_fixed_cost/term/current/execute` | 129.88µs | 79.362µs | −39.034% −38.929% −38.834% |
| `search_single_term_split/w3/setup` | 7.8341µs | 8.3042µs | +4.6750% +5.3450% +5.8151% |
| `search_single_term_split/w3/next` | 198.63µs | 186.62µs | −6.3957% −6.0750% −5.6893% |
| `search_single_term_split/w3/next_score` | 354.06µs | 363.34µs | +1.3352% +1.8715% +2.3966% |
| `search_single_term_split/w3/collect` | 108.06µs | 110.07µs | +1.8454% +2.0669% +2.2604% |
| `search_single_term_split/w100/setup` | 7.9132µs | 8.2696µs | +4.0042% +4.2426% +4.4836% |
| `search_single_term_split/w100/next` | 112.34µs | 105.68µs | −6.8317% −6.4636% −6.1587% |
| `search_single_term_split/w100/next_score` | 200.94µs | 204.21µs | +1.3983% +1.6499% +1.8886% |
| `search_single_term_split/w100/collect` | 73.177µs | 74.506µs | +1.5270% +1.8242% +2.0974% |
| `search_single_term_split/w199/setup` | 6.8143µs | 7.1410µs | +4.3406% +4.8063% +5.2502% |
| `search_single_term_split/w199/next` | 9.6213µs | 9.9948µs | +3.6406% +3.9530% +4.2858% |
| `search_single_term_split/w199/next_score` | 13.190µs | 13.721µs | +3.3007% +3.5609% +3.8338% |
| `search_single_term_split/w199/collect` | 13.991µs | 15.090µs | +6.2423% +6.7522% +7.1333% |

The interleaved A/B of the same two binaries (`ab4/ab4-table.txt`, base / head, round 1 then round 2) reads the same:

| bench | base r1 | head r1 | base r2 | head r2 |
|---|---|---|---|---|
| `search_fixed_cost/term/current/execute` | 129.06µs | 78.652µs | 128.41µs | 78.803µs |
| `search_relaxed/facets/deep` | 1.2821ms | 1.2372ms | 1.2831ms | 1.2246ms |
| `search_relaxed/l0` | 421.27µs | 401.87µs | 426.47µs | 404.97µs |
| `search_relaxed/l2` | 1.3259ms | 1.3055ms | 1.3253ms | 1.3128ms |
| `search_relaxed/plain` | 426.84µs | 401.99µs | 421.26µs | 399.37µs |
| `search_single_term_split/w3/collect` | 108.01µs | 109.41µs | 108.62µs | 109.53µs |
| `search_single_term_split/w3/next` | 197.02µs | 183.70µs | 197.35µs | 187.58µs |
| `search_single_term_split/w3/next_score` | 354.62µs | 360.06µs | 367.00µs | 360.45µs |
| `search_single_term_split/w3/setup` | 7.7256µs | 8.3918µs | 7.7233µs | 8.4930µs |
| `search_top10/and` | 399.49µs | 374.71µs | 396.49µs | 380.47µs |
| `search_top10/and_proximity` | 480.97µs | 462.98µs | 483.65µs | 460.07µs |
| `search_top10/or` | 1.1329ms | 671.67µs | 1.1238ms | 676.48µs |
| `search_top10/or50` | 24.042ms | 21.598ms | 23.208ms | 21.697ms |
| `search_top10/phrase` | 628.83µs | 605.19µs | 628.87µs | 606.49µs |
| `search_top10/term` | 73.396µs | 34.847µs | 71.972µs | 34.807µs |

- **Faster**: `search_top10/term` −53 %, `search_fixed_cost/term/current/execute` −39 %, `search_top10/or` −40 %,
  `or50` −9 %, `phrase` −6 %, `and` −5 %, `and_proximity` −4 %; the `search_relaxed` rows that score words −2 to −7 %;
  the pure walk `next` −6 % on `w3` and `w100`.
- **Slower**: the matchers' `setup`, +4 to +5 % in criterion and +9 % in the A/B (0.7 µs over 13 segments: a bigger
  `Postings`, with three vectors for the entries, their pairs and their norms, and a bigger `WordField`); the
  single-term block path `collect` +2 % on `w3` and `w100` and +7 % on `w199`, whose 15 µs are half setup;
  `next_score` +2 % (the A/B: −2 % and +2 %). `search_relaxed/l3` +3.4 %, `filters/never` +3.5 %, `facets/top` +2.6 %
  and `l2_every_step` +1.8 % are rows this change reaches little or not at all (`l3` and `filters/never` moved +1.5 %
  and +2.5 % on the run at `ffb66c2`, `l5/recency` +4.5 % and +0.7 % on two runs at `99d681f` and `ffb66c2`): the
  day's range, read as such.

## 6. Tests, review and mutations

- **Format tests**: the strict test decoder (`tests/segment/decode.rs`) reads both layouts and checks every MUST of
  SPEC §5.3.2 against the block's documents; reader cases for each new corruption (`tests/segment/sections.rs`:
  pairs out of order, a used slot after an unused one, no pair, a pair outside the term's bounds, a keyword pair
  with a norm, pairs that do not cover a document, first and last pair against `max_tf` and `min_norm`); the frozen
  `basic.pseg` and `multiblock.pseg` read, verify and equal today's writer but for the flag, the Skip entries (same
  last docids and offsets, `max_tf` the first pair's `tf`, `min_norm` the last pair's norm) and TermInfo's
  `skip_off`; the database fixtures of the older writers still open, a merge of their segments writes the flag.
- **Search-time corruption** (SPEC §7.3): a document above its block's pairs fails the search at that document under
  every strategy, on the block path and the per-document path, for a `term`, a `combined` word and an explanation;
  the block path skips what the per-document path skips (`the_block_path_skips_what_the_per_document_path_skips` and
  its `_above_the_pairs` twin, from the format change's review).
- **Bounds**: the pruning proptest (`tests/pruning.rs`) checks the block bound equals the best document's score bit
  for bit where the frontier fits and bounds it elsewhere, under the segment's statistics and under skewed ones;
  `tests/skip_pairs.rs` the same on built segments (1 to 6-pair frontiers), a merge and the memtable; the writer's DP
  against brute force on 5- to 9-pair frontiers (`segment::pairs`). The differential suite against the reference
  model, `tests/block_path.rs` and the counters test's `docs_scored` equality pass unchanged; the counters test
  asserts the stored bound never skips a block the tight ideal would not.
- **Review**: the format change got its own `code-reviewer` pass (no blocker; four should-fix items: the block path
  failing a search the per-document path completes on corrupt input, an untested multi-field check, a missing
  ROADMAP leaf, the ADR's data to land in the PR), fixed in `a5889d6`. A second pass over the whole range found
  one blocker (`PROGRESS.md` not regenerated after the new leaf) and four should-fix items (two wrong statements in
  this note and the ADR, mutation evidence older than the code, no tests pinning the hot-path commits), all fixed in
  the PR's last commit; its nit on two unreachable fallbacks in `BlockMax` (`unwrap_or(0)`, which would fail open) is
  not taken, so that the code stays the one the compare rows measured.
- **Tests pinning the hot-path commits** (from the range review): the bound cache (`a_cached_block_bound_is_the_bound_of_the_blocks_at_every_target`,
  a `combined` word whose fields' blocks end at different docids, the matcher's bound against
  `TermScorer::block_bound` at targets inside and across blocks), `block_min_norm` against `block_max().min_norm()`
  at every document of every list of the four golden segments (both layouts, lists with and without Skip entries),
  and `bound_of_tfs` against `block_bound` (a three-field property at small frequencies).
- **Mutations at the head** (`mutations/head/mutate.out`, each mutant's diff beside it; `scripts/mutate-head.sh`;
  run on `1f9e7be` plus this fix-up's tests and doc comments, the code of `8d4cb32`): every mutant failed a test. An
  earlier run on the tree before the format change's review (`mutations/pre-review/`) is kept as context; its
  block-path mutant targeted code the review fix-up replaced.

| mutant | caught by (some) |
|---|---|
| the block bound one ulp too low (`block_tf(...).next_down()`) | `pruning_matches_exhaustive`, `term_block_bounds_are_tight_under_any_statistics`, `the_bound_holds_and_stays_tight_under_other_statistics`, `the_block_path_yields_what_the_per_document_path_yields` |
| the writer drops a block's last pair | `segment_matches_model`, `golden_segment`, `a_segment_written_today_carries_valid_pairs_on_every_block`, `a_document_above_its_blocks_bounding_pairs_fails_the_search` |
| the reader skips the pairs' order check | `sections::postings_and_skip_rules` |
| the writer merges into three pairs | `the_merge_is_the_tightest_cut_into_four_groups`, `term_block_bounds_are_tight_under_any_statistics`, `sections::whole_list_rules` |
| the DP keeps the largest instead of the smallest line value | `the_merge_is_the_tightest_cut_into_four_groups`, `a_long_frontier_is_merged_into_four_groups_tightest_under_the_normalization` |
| no pairs check on the one-field per-document path | `a_document_above_its_blocks_bounding_pairs_fails_the_search`, `the_block_path_skips_what_the_per_document_path_skips_above_the_pairs` |
| no pairs check in a run of the block path (`over \|= false`) | the same two |
| no pairs check in `field_hits` (a `combined` word, explain) | `a_combined_word_and_an_explanation_fail_above_the_pairs` |
| a run with an uncovered document fails whole (the pre-review block path) | `the_block_path_skips_what_the_per_document_path_skips_above_the_pairs` |
| `verify` skips coverage | `sections::whole_list_rules`, `a_document_above_its_blocks_bounding_pairs_fails_the_search` |
| the block bound from the first pair only | `pruning_matches_exhaustive`, `term_block_bounds_are_tight_under_any_statistics`, `tight_and_merged_block_bounds_both_occur` |
| the field bound cache ignores its block | `a_cached_block_bound_is_the_bound_of_the_blocks_at_every_target`, `pruning_matches_exhaustive` and six more |
| `block_min_norm` off by one | `block_min_norm_is_the_blocks_min_norm_in_both_layouts` |
| `bound_of_tfs` sums the fields in reverse | `bound_of_tfs_is_block_bound`, once it had three fields and small frequencies: with two fields IEEE addition commutes, and a large sum saturates the score, so the first run of this mutant survived (`bound-of-tfs-order.diff`) and the property was tightened (`bound-of-tfs-order-3.*`) |

## 7. The `benches/compare` rows, the bound's own effect, and what is left

Two eligible runs at the head, `2026-12-03-200k-8d4cb32f1893-run1` and `-run2`
(`docs/benchmarks/compare-2026-12-03-200k-after-15.2.33.md`), against 15.2.34's two at `21b9522`:

| row | before, run 1 / run 2 (p50 / p99 ms) | after, run 1 / run 2 | Tantivy, after runs | ratio before | ratio after |
|---|---|---|---|---|---|
| `term` | 0.075 / 0.292; 0.074 / 0.286 | 0.071 / 0.272; 0.073 / 0.267 | 0.087 / 0.129; 0.087 / 0.127 | 0.86x / 2.28x; 0.85x / 2.27x | 0.82x / 2.11x; 0.84x / 2.10x |
| `and` | 0.086 / 0.377; 0.086 / 0.386 | 0.089 / 0.376; 0.091 / 0.385 | 0.083 / 0.246; 0.081 / 0.248 | 1.06x / 1.50x; 1.06x / 1.61x | 1.07x / 1.53x; 1.12x / 1.55x |

**The bound's own effect** (`bound-ab/`, the head's adapter, `profile` subcommand, context numbers; base index =
the old one-pair bound read from 40-byte entries, after index = the pairs; two rounds, alternating):

| | base index, r1 / r2 | after index, r1 / r2 |
|---|---|---|
| `from` alone, p50 ms | 0.257 / 0.262 | 0.123 / 0.124 |
| `term` row, p50 ms | 0.076 / 0.075 | 0.072 / 0.071 |
| `term` row, p95 ms | 0.201 / 0.199 | 0.133 / 0.131 |
| `term` row, p99 ms | 0.261 / 0.261 | 0.207 / 0.208 |
| `term` row, mean ms | 0.088 / 0.086 | 0.075 / 0.074 |

- **What the leaf asked for is met**: `skipped actual` on the row from 464 to 5 164 (toward the finding's 4 647
  tight-ideal blocks, past it through the shared threshold, §4), `docs scored` on `from` from 40 246 to 5 364 (the
  finding's 39 734, its index's view order, toward Tantivy's 14 889, and past it), the differential suite unchanged,
  the pruning proptest extended, two eligible rows before and after.
- **The p99 moved less than the work**: −6 % and −8 % on the harness, −21 % in one process; `from` −52 % at p50 (0.257 to 0.123 ms) and −44 to −48 % at
  p99 (0.297 to 0.166 and 0.154). With
  `from` halved the row's tail is other queries', flatter (p95 −34 %), and the harness adds about 0.06 ms per query
  that no bound reaches. `term` p99 is 2.10–2.11x Tantivy (2.01–2.06x on the intermediate runs at `ffb66c2`), still at
  or above DECISION.md's 2x go line.
- **`and` p50 +3.5 % and +6 %** on the harness (non-overlapping ranges), p99 flat: a conjunction scores the same
  documents and pays for reading and checking 48-byte entries and four products per block bound; not seen on the
  synthetic microbench (§5).
- **Left, for later leaves**: the term-level pair is still the loose one (ROADMAP 15.2.37, opened here); the decode's
  per-document work, which now dominates the scored documents' cost, is 15.2.35's; the conjunction's fixed cost of
  the larger entries is recorded here and in the compare doc, no leaf opened (its 1.07–1.12x p50 is far from any line
  DECISION.md draws).
