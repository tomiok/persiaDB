# ADR-0044: L5 `fallback`: the collection's static rank, then index recency, flagged in the response

- Status: proposed (amended by ADR-0047: `filters: "last_resort"` relaxes filters in one step after L5, which excludes L5's step alone; amended by ADR-0048: L5 keeps a compiled query's request filter, kept beside the compilation, whatever query a caller put in)
- Date: 2026-11-14
- Related: SPEC §6.2.3, §7.1.3, §7.3, §7.4, §7.5, §7.6, §7.7, §8.5; ROADMAP 7.4.11, 8.1.3, 8.1.4, 8.1.22, 8.2.5,
  8.2.6, 8.2.8, 8.2.9, 8.2.14, 8.3.2, 8.3.4; ADR-0037, ADR-0043, ADR-0047, ADR-0048

## Context

SPEC §7.6's L5 row says: "Per collection: `static_rank` (top by static rank / recency), `none`", and §6.2.3 adds that
without `ranking.static_rank` the fallback returns "the most recently indexed documents". Until now the plan listed
L5 but its transform built no step, so a query no level could relax returned nothing. Several things were open:

- Whether filters and excluded clauses still apply, and how L5 avoids returning what earlier levels already did.
- What "recency" is. Nothing on disk records when a document was written: a segment's docids are in write order,
  and segments are listed in commit order, but a merged segment is added after the kept segments (§8.5), so the
  only order there is, location, is not write order once a merge commits.
- How L5 orders its hits beside a request's sort, cursors, facets, the budget and the limits.
- What the response says, and how "clearly flagged" shows.
- How to make it cheap: L5 has no words to score, and scoring every document would be a full scan per query.

## Decision

1. **One step, `fallback`, that only selects.** Its query is L0's root `must_not` and `filter` around `match_all`
   (`match_all` alone without either): a compiled query's excluded clauses and the request's filter, a programmatic
   root `bool`'s `must_not` and `filter`, nothing for any other root. Filters are not relaxed at L5 (`filters:
   "last_resort"` adds one step after L5 that drops them, ADR-0047), and excluded clauses stay excluded: a user who wrote `-blue` never gets blue
   documents back. `fallback: "none"` builds no L5, as before. Amended by ADR-0048: the request filter is kept beside
   the compiled query, which is replaced only through `Compiled::with_query`, and L5 reads it from there beside the root
   `bool`'s `must_not` and `filter`, so a query a caller put in no longer falls back without it.
2. **Earlier hits are excluded as at every step** (ADR-0037 item 2): the cascade puts the steps searched before L5
   in its `must_not`, so L5 returns the documents no stricter step matched, once. Deleted and replaced documents are
   never matches (§7.3), so L5 never returns one, nor a document the filter drops: since ADR-0048, also when a caller
   put a query of their own in place of the compiled one.
3. **L5 ranks by its own order, whatever the request's sort**: static rank descending (SPEC §6.2.3's
   `weight · fn(v)`, the hit's score), then recency. The request's sort has nothing to rank here (every text score
   would be 0), and a column sort such as `price` ascending is not "the collection's best documents". The hits still
   state the request's sort values (a `score` key is the static rank), so a cursor validates as usual; a cursor from
   an L5 hit pages by L5's order from its location, re-reading the static rank there (same snapshot and memtable
   view, which §7.4 enforces). Each hit's rank score is its step's, so L5 ranks below every earlier step.
4. **Recency is index location, reversed**: the memtable first, then segments from the last the manifest lists to
   the first, each by docid descending. It is deterministic per snapshot and memtable view, so every page agrees, and
   an upsert, a new document in the memtable, is the most recent. It is *not* write time: once a merge commits, its
   documents (older) rank above segments flushed after its inputs. SPEC §6.2.3 and §7.6 say so explicitly. A static
   rank orders the same whatever segments hold the documents; only ties may move with a merge. A durable
   per-document index order copied through merges is ROADMAP 8.2.8 (v1.1). Without a static rank, or with weight 0,
   every score is 0 and recency alone orders.
5. **Cheap, nothing scored.** With a static rank, each segment visits its FOR blocks best first, by the best key a
   block can hold (the static rank of its bound, the minimum plus `2^width − 1`, at its last docid), and stops at the
   first that cannot beat the worst hit kept: no later block can. Within a block, each candidate's column key is
   compared with the block's smallest key whose static rank reaches the worst kept hit's (a binary search over the
   block's key range, again only when that hit changes), so a losing document costs a key read, not a `log1p`. The
   static rank never decreases with the key, so both bounds are exact. An `f64` bound is capped at `f64::MAX`'s key
   (stored floats are finite), as the loose bound may reach the keys of `+∞` and NaN. The memtable has no bounds and
   is walked in docid order. The FOR bound is loose: values spread over their range give every block the same one,
   and then every key is read (ROADMAP 8.2.9). By recency alone, views are read newest first, each from its last
   docid back in windows that double (a fresh matcher advanced to the window's start), and the walk stops once it
   holds the hits the page needs. The first window is 64 candidates, so a page of 10 whose candidates all match reads
   one; filters or exclusions that reject candidates make it read larger ones. With facets, every candidate is
   visited and counted, as for any step (§7.5). Views are walked one after another, not on the pool: the recency
   walk's early stop needs the order.
6. **The response.** `level` is `fallback` when L5 was built and not skipped, `applied` lists `fallback` (`:cut` or
   `:skipped` when §7.1.3's limits, counting the steps it excludes, cut or skip it), `effective` is the excluded
   clauses alone (empty when there are none: no word was searched), `corrected` is empty. The explicit marker is
   `Relaxation::fallback`, `"fallback": "static_rank" | "recency"` in JSON: set when L5 is the hit step (ADR-0043),
   so it says both that the hits are the collection's ranking rather than matches of the words, and how they were
   ordered. It is absent when L5 was built but found nothing (a filter no document passes). The facade (`persia`,
   ROADMAP 10.x) and the server's response (§12) carry the field as the engine states it, as they carry the rest of
   `relaxation`.
7. **Cascade rules unchanged.** L5 is built only when the cascade reaches it, collects only the hits still missing
   (`fill` lets it complete a page below the earlier hits), is rebuilt on cursor pages, honours the budget at its
   reads and is dropped whole when the budget passes during it (`truncated`), and turns the request's deadline and
   cancellation into errors. An explained L5 hit is `Explanation::StaticRank { score, value }` (§7.7): its plan,
   whose score is 0, does not explain it.

## Consequences

- By default (`fallback: "static_rank"`), a query no level relaxes now returns the collection's top documents,
  flagged. Tests that assumed L5 builds nothing set `fallback: none` or expect the L5 hits.
- The differential suite (`tests/differential.rs`, invariant 5) models L5: its schema has no static rank, so the
  reference checks the step's matches and recency order. `tests/relax_fallback.rs` checks static rank and recency
  against an oracle over random puts, upserts, deletes and commits, with filters, an excluded word and L2 before.
- `search_relaxed/l5/recency` and `search_relaxed/l5/static_rank` measure the step (docs/benchmarks.md).
- A cursor from an L5 hit reads one column value to find its place; a request sorted by a column still pays one
  column read per L5 hit for its sort values.
- After a merge, "recency" may surprise: merged documents count as newer. ROADMAP 8.2.8 is the fix; until then the
  SPEC states it.

## Alternatives considered

- **A per-document index sequence now** (a hidden column written at flush and copied by merges): true write-order
  recency, merge-stable. It is an on-disk format change (SPEC, version or feature flag, ADR, golden fixture), out of
  this leaf's scope; deferred to ROADMAP 8.2.8 (v1.1).
- **Order L5 by the request's sort**, with the static rank as the score: a score sort would break ties by location
  ascending (oldest first), the opposite of recency, and a column sort would not be "top by static rank".
- **Document id order for ties**: merge-stable but not recency, which SPEC promises.
- **Score every document by static rank** (a full scan): simple, but O(documents) per query; block bounds and the
  backward recency walk read a few blocks or windows for a page.
- **A boolean marker**: it would not say how the hits were ordered; `"static_rank" | "recency"` says both.
- **Relax filters at L5**: filters are hard constraints (permissions, tenancy); relaxing them is ROADMAP 8.2.6's
  explicit opt-in, one step after L5 (ADR-0047).

## Amendment (2026-11-28): every query hit adds the static rank (ROADMAP 10.1.45)

L5 ranked by the static rank while no other hit scored it, so `ranking.static_rank` changed only the order of
fallback hits, against SPEC §6.2.3 ("the scorer adds `weight · fn(v)`") and §7.2's total. Every hit of a query now
adds it: a plan of a collection with a static rank wraps its root matcher, which adds the contribution read from the
view's column after the query's score, and bounds it for pruning by the contribution of the largest key the column's
FOR blocks allow (0 for a column without values; SPEC §7.3). That key is read once per segment and kept on it, since
a segment never changes, so a search does not walk the column's blocks again. L5 is unchanged: its walk enumerates
its candidates with the plan's unscored matcher (`SearchPlan::candidates`), and its hit score is the contribution
alone, so nothing is counted twice. Both read the contribution through one function (`score::key_contribution`); L5
bounds a block by the contribution of `score::largest_key`, the block's largest key, and the query bounds a segment
by `score::largest_contribution` of the largest key of the whole column, which `column_largest_key` (in
`search::static_rank`) walks its FOR blocks for. So an L5 hit and a query hit of the same document state the same
contribution. Explained query hits gain a `with_static_rank` node (SPEC §7.7).

**Why the scorer, not SPEC.** The schema puts the option under `ranking`, SPEC §6.2.3 and §7.2 state the sum, and the
use the option exists for (sales, popularity, freshness lifting otherwise equal text matches) needs it in every
ranking, not only when no word matched. Reading SPEC down to "static rank orders L5 only" would leave a ranking option
that ranks nothing a caller searches for. The cost is a column read per scored document and looser bounds (measured in
`docs/benchmarks.md`, `search_static_rank`), only in collections that set a static rank; others plan exactly as
before (no wrapper).

## Amendment (2026-11-28): the differential suite draws a static rank (ROADMAP 10.1.65)

The second Consequence above says the differential suite's schema has no static rank, so its reference checks L5's
matches and recency order alone. It no longer holds: most cases of `tests/differential.rs` now draw a static rank (on
an `i64`, `f64` or `datetime` field, either `fn`, a weight that may be 0; the other cases keep none), and the reference
cascade models items 3 and 4 and the amendment above. A hit of a step that scores a query scores the reference's
score plus the reference's contribution; an L5 hit scores the contribution alone; and L5's hits are in the
reference's order, the contribution descending, then the document written last first. That last key is recency as
item 4 defines it only because the suite commits no merge (item 4: location is not write time once one does), so the
model counts writes and reads no location of the engine's. The response's `fallback` (item 6) is compared too:
`static_rank` when the weight is above 0, `recency` otherwise.

A total is held to the reference within the query's tolerance (`1e-9` of the query's scale) plus the rounding of the
sum, never a share of the contribution: a `linear` rank of a `datetime` contributes about 10⁹, and a tolerance
relative to it would be as wide as a whole text score. Since such a contribution's rounding still hides a small
error in the query's score, the query's tree of every explained hit is also held to the reference's query score at
the query's own tolerance.

The suite counts the edges its checks compare (a document without a value, a `-0.0`, a contribution saturated at
`f64::MAX`, a weight of 0). Where the counts are asserted:

- **In fixed cases written by hand**, on every run, whatever `PROPTEST_CASES`, `PROPTEST_RNG_SEED` and the features
  are: they draw nothing. Four tests run their histories through the suite's own checks, which compare the engine
  with the reference after every operation, then assert the counts of their own cases and the results SPEC gives:
  - `a_weight_of_0_is_no_static_rank_by_hand`: for each type and `fn`, over documents that hold the type's
    extremes, a search answers exactly what it answers in the collection without a static rank. A query's hit has no
    `with_static_rank` node and scores its query's score; an L5 hit scores 0 and states no value, in recency order.
  - `static_rank_extremes_by_hand`: each type's extremes (`i64::MAX`, `i64::MIN` and 2⁶⁰; `f64::MAX`, ±10³⁰⁰,
    10⁻³⁰⁰ and `±0.0`; the last and the first datetime; a negative one, a 0 and a missing value of each) under
    `linear` at the weights 1 and 1000 and under `log1p` at 1000, in a query's hit and in an L5 hit. Each value and
    each `linear` contribution is compared bit for bit with a number worked out by hand from SPEC §6.2.3. A `log1p`
    contribution is compared bit for bit with `weight · ln_1p(max(v, 0))` as a float computes it, which the test
    holds to 13 digits of the logarithm worked out by hand. Only an `f64` field under `linear` can reach
    `f64::MAX`, and the test says so of each type; a negative value contributes 0.
  - `static_rank_edges_by_hand`: a missing value, a `-0.0` and a contribution past `f64::MAX`, on an `f64` field.
  - `l5_ranks_by_static_rank_then_recency_by_hand`: one L5 order for every type, `fn` and a weight of 0. It also
    asserts the counts of the common draws named below, of its own cases (the query node's missing value is
    asserted by the two tests above it).
- **In the random cases**, none. A case's static rank and its documents' values are draws, not built on purpose, so
  a run may leave any of these counts at 0 while every comparison passes, and no assert counts on them: the test
  prints which of them its cases did not reach (shown under `-- --nocapture`, as a passing test's output is
  captured), and fails nothing. That holds for the common draws (a collection
  with a static rank and without, each type and `fn`, L5 ordered by recency and by the static rank, an older
  document above a more recent one, equal static ranks, and a document without a value: each was drawn by 6 or more
  of a run's cases on the three seeds measured, the suite's own, 1 and 2) as for the rare ones (a `-0.0`, a
  saturated contribution, a weight of 0). As first written, this amendment asserted the rare ones on the suite's own
  seed alone and the common ones on any seed, in a run that leaves `PROPTEST_CASES` unset; a change of the draws
  would have broken either, and the nightly run (`just test-slow` sets `PROPTEST_CASES`) asserted neither, so the
  fixed cases above replaced both.

After the last operation of each case with a static rank the suite also compares a match-all query: a document may
hold no word, and then no word finds it, so no other query is sure to have its `with_static_rank` node compared. No
coverage assert counts on that query.

**An explained L5 hit at weight 0 states no value.** The suite found the one point where the engine and a letter
reading of SPEC §7.7 differed: SPEC said the `static_rank` node states "the field's value it came from (none when the
document lacks it)" and did not name a weight of 0, while the engine states none in a collection whose static rank
has weight 0, also for a document that has a value (`Ranking::of` gives such a collection the recency walk, which
reads no column). SPEC §7.5.2 and §7.7 and the rustdoc of `Explanation::StaticRank` now say what the engine does, and
the suite compares the value exactly: the document's above weight 0, none otherwise. The reasons for writing the
engine's reading into SPEC rather than changing the engine: a weight of 0 is no static rank everywhere else (§7.2 adds
nothing, §7.6 ranks by recency and the response says `"recency"`, §7.7 gives a query's hit no `with_static_rank`
node, so the value is stated nowhere for it); the node states the value the score "came from", and a score of 0 at
weight 0 came from none; and it is what the engine already does, so no response changes. The other reading, a node
that states the document's value at weight 0, would be one column read per explained L5 hit and a few lines in
`hit_values`; it was not taken, and stays open to a caller who needs it.
