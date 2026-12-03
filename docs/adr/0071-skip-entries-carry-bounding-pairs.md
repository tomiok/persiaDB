# ADR-0071: Skip entries carry the block's bounding pairs, behind the first `incompat_flags` bit

- Status: proposed
- Date: 2026-12-02
- Related: SPEC §5.1, §5.3.1, §5.3.2, §7.2, §7.3, §15; ROADMAP 15.2.30, 15.2.33; ADR-0027 (the 40-byte entry);
  `docs/perf/2026-12-02-term-p99.md` §5, `docs/perf/2026-12-02-skip-pairs.md`

## Context

SPEC §5.3.2's `Skip` entry bounded a postings block by two numbers taken from different documents: `max_tf`, the
block's largest frequency, and `min_norm`, its smallest norm byte. Scored together as if one document had both
(`FieldHit::from(BlockMax)`, SPEC §7.2's monotonic form), they are an upper bound of every document's score under
any statistics the engine can later score with: a different average field length after a merge or in the collection
statistics, another `k1` or `b`. The bound is loose on exactly the lists where block-max WAND should pay: on a
128-document block of a common word, the document with the most occurrences and the shortest document are almost
never the same one. The measurement half of ROADMAP 15.2.30 (`docs/perf/2026-12-02-term-p99.md` §5) counted it on
the comparison harness's 200k index, `term` row, each view's final threshold applied to every block: the stored
bound would let the threshold skip 293 of the row's 7 995 blocks (8 of `from`'s 324), the block's best document's own
score 4 647 (279 of 324); Tantivy, whose skip list stores the (fieldnorm, frequency) pair of the block's best
document under the segment's own average field length, scores 14 889 of `from`'s 41 257 postings where persia scores
39 734 of 41 235.

Tantivy's pair is tight but not an upper bound once the statistics change: which document scores highest in a
block depends on the length normalization (`b` and the average length), so the pair of the best document under one
normalization can sit below another document's score under another (two documents `(tf 1, len 10)` and
`(tf 5, len 1000)` swap places between an average length of 100 and one of 10 000 at `b = 0.75`). Tantivy accepts the
rare miss; SPEC §7.3 does not ("pruning never changes results": pruned and exhaustive top-k are the same hits, scores
bit for bit), and its corruption rule ("a bound is only as good as the block it describes") makes a document scoring
above its block's bound fail the search. ROADMAP 15.2.33 asks for a tight bound that keeps both. So: no single
`(tf, norm)` pair is both tight and an upper bound under every later statistic. The bound must come from more than
one pair.

Two multi-pair forms were measured before deciding (`docs/perf/2026-12-02-skip-pairs.md` §2, the probe
`hull-probe-base.txt` over the 200k `term` row's 7 887 blocks that had a threshold):

1. **Convex hull.** The documents that are the block's best under *some* normalization are the vertices of the lower
   convex hull of the points `(len/tf, 1/tf)`; storing them and taking the largest of their scores is the true block
   maximum under any `(b, avglen)`, in exact arithmetic. Hull sizes were 1: 3 264, 2: 3 767, 3: 813, 4: 38, 5: 5
   blocks; three stored vertices (the rest merged) would let the final thresholds skip 4 646 of the 4 647 ideal
   blocks. But the reader scores in floating point: a document strictly inside the hull can round above the vertex
   optimal at the query's normalization when the exact gap is within a few ulps, so the bound needs a relative margin
   (`2^-40`, say) to be exact, and the margin forfeits the exact ties, which are 5 % of the skippable blocks (230 of
   4 646: a block whose best pair is the `k`-th hit's own `(tf, norm)`): 4 416 skipped. It also needs exact rational
   arithmetic in the writer and in `Segment::verify` (cross products of `tf` and `len`).
2. **Frontier (dominance).** A pair `(tf, norm)` *covers* a document when `tf` is at least the document's frequency
   and `norm` at most its norm byte; every score form the engine has (§7.2) is monotonic in the frequency and antitone
   in the norm byte, in floating point as in exact arithmetic (each step is monotonic, the per-norm denominator table
   never decreases). So the largest score of a set of pairs covering the block is an upper bound of every document's
   score, bit for bit, under any statistics, with no margin: exactly the argument the one loose pair relies on today.
   The tight choice is the frontier, the documents' pairs no other covers, merged into neighbouring groups when too
   long. Frontier sizes were 1: 83, 2: 1 000, 3: 2 748, 4: 2 586, 5: 1 049, 6: 316, 7: 84, 8 or more: 21; stored
   whole or merged into K pairs, the final thresholds would skip 293 (K = 1, the loose pair), 2 661 (2), 4 280 (3),
   4 626 (4), 4 646 (5) and 4 647 (6) blocks, and the bound equals the block's best document's score on 7 544 of the
   7 887 blocks at K = 4.

## Decision

1. **The entry stores up to four bounding pairs, no separate `max_tf` and `min_norm`.** A 48-byte entry:
   `last_docid u32`, the three `u64` offsets, then four `(tf u32, norm u8)` slots, the unused ones zero after the used
   ones. The pairs MUST cover every document of the block, be ordered by `tf` strictly decreasing and `norm` strictly
   decreasing too (the shorter field holds the word less often: no pair covers another), and be at least one; the first's `tf` is the block's largest frequency and the last's `norm` its
   smallest norm byte, so `max_tf` and `min_norm` are still there, as the first and last pair (the decoder's frequency
   check and the per-document norm check keep working on them). Four: the frontier scheme at K = 4 reaches 99.5 % of
   the ideal skips (4 626 of 4 647), K = 3 only 92 % (4 280), and five or six pairs would take a 64-byte entry for
   0.5 %. Dropping the redundant `max_tf` and `min_norm` fields is what makes four pairs fit in 48 bytes: 8 more bytes
   per 128 postings than before, 0.06 bytes per posting.
2. **Dominance, not the hull.** The frontier scheme is exact in floating point without a margin, keeps the exact
   ties (the `k`-th hit's own pair skips every other block whose best pair it is), and its coverage rule is one
   comparison of two integers per pair, in the reader, in `Segment::verify` and in the SPEC. Without a margin the
   hull would skip 20 blocks more than the chosen scheme (4 646 against 4 626 of 4 647); with the margin floating
   point needs, 210 fewer (4 416): it would cost exact rational arithmetic in the writer and in verify, a margin
   constant in the SPEC, and a bound that is no longer the score of a real document, for fewer skips.
3. **The writer stores the frontier, merged by a max-min dynamic programme when longer than four.** Per block, the
   distinct `(tf, norm)` pairs sorted by `tf` descending; a pair joins the frontier when its `norm` is below every
   norm before it. With more than four, the frontier (in that order) is cut into at most four groups of neighbours,
   each stored as `(largest tf, smallest norm)` of its group, choosing the cut that makes the bound under the
   segment's own statistics (the field's `b`, the segment's own average field length as the writer computes it from
   the documents it writes) as low as possible: the group dominators' smallest line value `1/tf + r · len/tf` with
   `r = b / ((1 − b) · avglen)` (the value of the document whose score is largest is the smallest; `b = 1` compares
   `len/tf` alone, `b = 0` compares `1/tf` alone), ties broken by the earliest start of each group, found walking back from the last group (deterministic; not the lexicographically first set of cuts). The DP is `O(m² · 4)` on at most
   128 points. The choice uses `f64` (the line values); IEEE arithmetic is deterministic for one sequence of
   operations, so a merge and a flush of the same documents write the same bytes (SPEC §5.5), which the merge tests
   check. A reader never depends on the choice: any covering set is valid.
4. **A segment says which layout it has with `incompat_flags` bit 0, `skip_pairs`.** SPEC §15 reserves
   `format_minor` for additive changes a reader can ignore, and a reader of 40-byte entries cannot read 48-byte ones,
   so this is the first `incompat_flags` bit. This writer sets it on every segment (a segment without a `Skip`
   section included: one rule, "written with pairs"). A reader opens both layouts: without the bit, the 40-byte
   entry's `(max_tf, min_norm)` is the block's one pair; with it, the four slots. A build before this one refuses a
   segment with the bit as unsupported, never misreads it. `format_major` and `format_minor` stay 1 and 0. The
   container header's flags are untouched (a container holds segments of both kinds, SPEC §15).
5. **The corruption rule gains one check.** SPEC §7.3: a scored document whose per-field product
   `tf · (w_f / denominator)` is above the largest of its block's pairs' products is corruption (a covering pair's
   product is at least the document's, so a valid block never fails), beside the frequency check at decode and the
   norm check at scoring, which stay on the first and last pair. `Segment::verify` checks the pairs' order, count,
   consistency with the TermInfo record and that they cover every document of the block; the strict test decoder
   checks every MUST of the layout against the block's documents (the frontier when it fits, a partition of it when
   it does not) without pinning the writer's cuts, which the golden files pin.
6. **The TermInfo record is unchanged.** Its `(max_tf, min_norm)` stays the whole-list bound (MaxScore's and the
   bound of a list shorter than a block), as SPEC §5.3.1 now says. ROADMAP 15.2.37 holds the follow-up.
7. **Golden files.** The frozen `segment/v1.0/basic.pseg`, `multiblock.pseg` and the `database/v1.0` files written
   before are kept and opened (flags 0, 40-byte entries, their stored bounds checked as the one pair); the byte-stable
   files of today's writer are `basic-skip-pairs.pseg`, `multiblock-skip-pairs.pseg`, `blob-ref-skip-pairs.persia` and
   `emptied-skip-pairs.persia` (SPEC §15).

## Consequences

- On the 200k `term` row, with each view's final threshold, the stored bound lets 4 626 of the 7 887 blocks with a
  threshold be skipped where the loose pair let 293 (the probe); what block-max WAND actually skips with its running
  threshold, and what the row's p99 does, is in `docs/perf/2026-12-02-skip-pairs.md`.
- Every segment this build writes is unreadable by builds before it (`UnsupportedSegment::IncompatFlags`). Nothing has
  been released, so no compatibility promise is broken (SPEC §15); mixed databases read, and merges rewrite old
  segments with pairs.
- 8 bytes more per postings block (48 against 40): about 0.06 bytes per posting, under 0.1 % of the 200k index.
- The writer computes a frontier per block (a sort of at most 128 pairs) and, on the blocks whose frontier is longer
  than four (19 % of the `term` row's), a small DP; indexing throughput is measured in the compare rows beside the
  query rows.
- `BlockMax` carries the pairs; `FieldHit::from(BlockMax)` is gone (a block bound is no longer one hit).
  `TermScorer::block_tf` bounds one field's addend over a block from its pairs, and the word matcher sums the
  fields' addend bounds, cached per block, with `TermScorer::bound_of_tfs`; `TermScorer::block_bound` is the same
  bound from the blocks, the reference the cached path must equal bit for bit. The reader keeps a skip entry's walk
  data apart from its pairs, so the per-document walk reads 32 bytes per entry, as `docs/perf/2026-12-02-skip-pairs.md`
  §5 measured it must.

## Alternatives considered

- **Tantivy's pair** (the best document under the segment's statistics): tight, 5 bytes, not an upper bound under
  other statistics; SPEC §7.3 forbids the miss.
- **The block's maximum score as an `f64`**: not stat-independent at all (it bakes `idf`, `avglen`, `k1`, `b` in).
- **The convex hull with a rounding margin**: measured above; exact only with a margin that forfeits the ties, and
  heavier to specify and verify.
- **A variable-length entry (the whole frontier)**: random access to entry `k` by `skip_off + k · 48` is what makes
  `shallow_advance` and the extent reads cheap (ROADMAP 15.2.35 wants them cheaper still); four fixed slots keep it.
- **Re-deriving a bound from a stored pair under the statistics in force**: a single pair cannot be made an upper
  bound of the other documents by any re-derivation, since which document is best changes with the statistics.
- **`format_minor` 1 instead of a flag**: readers never branch on the minor (ADR-0008, SPEC §15), and an old reader
  would then misparse the 48-byte entries as 40-byte ones.
- **Keeping `max_tf` and `min_norm` as fields and adding three pairs**: the same 48 bytes with one pair fewer
  (K = 3: 4 280 skipped blocks against 4 626); the first and last pair already are those two numbers.
