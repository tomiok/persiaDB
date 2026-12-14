# ADR-0074: Explicit `OR` in user text: an uppercase operator that binds tighter than AND, each group one required clause, relaxed inside

- Status: proposed
- Date: 2026-12-09
- Related: SPEC §6.3.2, §7.1, §7.1.1, §7.2, §7.4, §7.6; ROADMAP 10.1.70, 10.1.71, 10.1.72, 8.4.8; ADR-0036, ADR-0037, ADR-0038,
  ADR-0039, ADR-0040, ADR-0042, ADR-0046, ADR-0048, ADR-0056, ADR-0057, ADR-0062, ADR-0063

## Context

User text (`q`, SPEC §7.1.1) is AND-only, and the query AST is internal (ADR-0063), so a caller cannot ask for
`a OR b`. BENCHMARKS.md §7.1 `query.bool` needs a disjunction through the public request, and `benches/compare`
reports its informational `or` row as `unsupported` on persia (DECISION.md). The maintainer decided on 2026-11-29 that
explicit OR is in v1.0 and additive. User text stays AND by default, `a OR b` turns OR on, and nothing changes for
text without OR.

The compiler and every relaxation level are built on one invariant: where the compiled query has a root `bool` around
the clauses' parts (a single required part is the query itself until a filter join wraps it, SPEC §7.1.1), that root
is a `bool` of `must` and `must_not` with no `should` and `minimum_should_match` 0, and each clause's parts are
entries of those lists at fixed indexes. Several things read that shape:

- the filter join (ADR-0048, ADR-0056);
- `Compiled::parts`, `root`, `extra_must` and `with_query`;
- the L1–L4 guards, which skip a root with `should` clauses;
- L2's definition of a term (ADR-0038);
- L3's last term and its reading of nested `should` clauses as one word's per-field readings (ADR-0040, ADR-0057);
- L4's corrections (ADR-0042);
- the round trip "`effective` compiles to the same query" (SPEC §7.1.1).

The design has to fit that invariant, or replace it everywhere.

## Decision

1. **The operator.** `OR` is the operator where a clause of the text (as the lexer splits it) is exactly the two
   ASCII capitals, with no `-` or `field:`: `"x"OR y` is `"x" OR y`. `or`, `Or`, `ＯＲ`, `OR,`, `-OR`, `title:OR` and `"OR"` stay text. This
   follows Google and Lucene's classic parser: lowercase `or` in natural text ("black or white") is a word, as before,
   and a stopword under `en` only (`standard` and the other language analyzers keep it).
2. **Precedence.** `OR` binds tighter than the default AND, and a chain is one flat group:
   - `a b OR c` is `a ∧ (b ∨ c)`;
   - `a OR b c OR d` is two groups;
   - there are no parentheses.

   An operand is a non-excluded word, `"phrase"` or `field:` clause, compiled as it would be alone. `field:` scopes
   its own operand only.
3. **Degenerate input.** Several `OR`s in a row between two operands are one operator. An `OR` that joins no two
   operands (leading, trailing, alone, or beside an excluded clause) is left out, not read as the word `or`. Reading it
   as a word would break the `effective` round trip under an analyzer that keeps `or` (`standard`). For example, in
   `a OR -— b` the `-—` analyzes to nothing and is left out:
   - read as a word, the `OR` would make the query `a ∧ or ∧ b`, but its effective text `a OR b` would compile to a
     group (the rejected reading);
   - left out, it makes the query `a ∧ b`, with effective text `a b` (the decision).

   Quoting (`"OR"`) searches the word. An operand that analyzes to no token is left out of its group, which then requires
   one of its other operands (`shoes OR the` under `en` requires `shoes`, as Lucene reads it). A group with one operand
   left is that operand's clause (of its form, with the group's span), which still lists that operand with its own span
   and still ends an L1 run. A group with none is left out.
4. **Compiled form.** Each group is one entry of the root `must`: `bool { should: [operands], minimum_should_match: 1 }`.
   An operand of several parts becomes a `bool` requiring them. The root keeps no `should` clauses and
   `minimum_should_match` 0, so every reader of the invariant above is unchanged. A query that is one group is that
   `bool`, a single part, wrapped by a filter join as every single `bool` part is. `minimum_should_match` is 1 explicitly,
   though a `bool` without `must` already requires one `should`, so the group stays a disjunction beside any filter.
5. **Clause model.** A group is one clause of a new form, `ClauseKind::Or`:
   - its span runs from its first operand to its last, with its `OR`s and any left-out operand inside;
   - its part is its one `must` entry;
   - it lists its compiled operands, each with its span, form and stopword flag;
   - it is a stopword when every compiled operand is one.

   `effective` is unchanged, the clause spans joined by spaces. It still recompiles to the same query, since a span
   holds its `OR`s only between operands.
6. **The cut and the limits.** A group is kept whole or left out whole. A group cut short would require more than the
   text asked, while dropping a group only loosens the query. `max_text_len`'s cut therefore leaves out a group that
   does not end inside it, and a non-excluded clause that a bare `OR` after it would continue. To see that `OR`, the cut
   reads past the cap only the whitespace after it, then 2 bytes and one character. The whitespace is not bounded, or a
   text without `OR` could compile otherwise than before; it is bytes the request already holds. Clause limits leave a group out whole, with every later clause.
7. **Scoring.** §7.2's `bool` sum applies: a document scores the operands it matches, in text order. There is no
   coordination factor, and equal operands are not deduplicated. A group is no word for the proximity bonus (ADR-0036),
   so it pairs with neither neighbour.
8. **Relaxation.** A group is one required clause to every level. The cascade does not change: `min_results` counts
   hits from the top, every level builds from L0, and steps nest and exclude as before.
   - L1 ends a run at a group and does not expand inside it (ROADMAP 10.1.71, v1.1).
   - L2 keeps or drops a group whole, as one term. A group's IDF is the largest of its operands' that some document
     holds, so a typo operand does not lend it the largest IDF. A query that is one group has one term, so L2 builds no
     step.
   - L3 and L4 rewrite a group's word operands in place. Its phrase and `field:` operands stay exact. When the group
     is the last required clause, the last term is its last operand's last part, if that operand is a word (`red OR
     blu` completes `blu`; `red OR blu green` completes `green`). In a group the other operands are optional, so
     `prefix:last` ranks completions of the last operand above completions of the others, and `fuzzy:1` holds
     documents within one edit of one rewritten operand per group. L4 corrects a one-part word operand and replaces
     its span inside the group's in `effective` (a correction `OR` is written `"OR"`). A step does not match a
     superset of L0 (a `prefix` keeps its 50 terms by `df`), and need not: each step excludes the earlier ones.
   - L5 drops a group with the other required clauses, and L6 keeps it.
9. **Request API.** §7.1.4 does not change: OR reaches a caller through `q` only, and the AST stays private.
10. **Cursor token version 3.** The layout does not change, but what `q` means does, and the fingerprint hashes `q` as
    written: a version-2 token for text holding `OR` would pass it and page another ranking (other steps, other
    matches) without an error. Version 3 refuses every version-2 token with the invalid-argument error that names the
    version. A clear error is better than a silently different page, and before 1.0 there is no compatibility promise.

## Consequences

- Text in which no clause is exactly `OR` compiles exactly as before: the existing tables, the differential
  suite and the relaxation suites hold unchanged.
- `benches/compare` sends its `or` row as the query words joined by ` OR `: one group, as Tantivy's disjunctive
  baseline.
- A group inside an AND query is a disjunction under a conjunction. It gets the AND path's bounds, not a pure-OR
  pruning of its own. A query that is one group runs as a `bool` of `should` clauses.
- L1 does not expand synonyms inside a group in v1.0 (ROADMAP 10.1.71). `new york OR boston` requires `new`, as
  web search reads it; `"new york" OR boston` is the way to write the other reading.
- `CompiledClause` gains its operands and `ClauseKind` the `Or` form. Both are `#[non_exhaustive]`, so the change is
  additive.
- These must learn `OR`, including its decoys (`or`, `Or`, `"OR"`, stray and doubled `OR`s, `OR` beside `-—`):
  - the reference model and the differential suite (`should` ranking);
  - the relaxation suites;
  - the query-text proptests (round trip, "a cut only loosens");
  - the `query_text` fuzz target's seeds.
- A query term spelled `OR` in capitals is searched only quoted. Under `en` `or` is a stopword anyway,
  but under `standard` and the other language analyzers `portland OR` no longer requires `or`.

## Alternatives considered

- **Case-insensitive `or`.** Rejected: it changes ordinary text ("black or white shoes"), against "additive".
- **Lucene-classic precedence**, where `a b OR c` makes `a` optional. Rejected: implicit AND stays the rule, and
  in web search `OR` binds its neighbours.
- **A root `should` with `minimum_should_match` 1.** Rejected:
  - it holds only one group;
  - the filter join would wrap it, so `Compiled::parts` would read the wrapper;
  - every L1–L4 guard would skip the query.
- **A bare `OR` read as the word `or`.** Rejected: it breaks the `effective` round trip (decision 3).
- **Two `OR`s read as words, or both left out.** Rejected: `a OR OR b` means `a OR b`.
- **Negated operands (`-a OR b`) and `-` before a group.** Rejected: they need grouping syntax. Excluded clauses keep
  their meaning.
- **Keeping a group's whole operands at a cut.** Rejected: it narrows the query.
- **An operand with no token makes its group match every document** (the group left out, as a no-token clause is).
  Rejected: `cats OR the` would drop the requirement on `cats`; Lucene requires the other operands.
- **OR queries skip L1–L4.** Rejected: `rde OR bleu` would go from L0 straight to L5, against the typo-tolerance
  pillar.
- **Synonyms per operand (L1).** Deferred to ROADMAP 10.1.71: it needs nested expansion units, and OR already widens.
- **A structured `query` or `should` key on the request.** Rejected for v1.0: two ways to say one thing, and an AST in
  the public API that ADR-0063 keeps private.
- **`|`, `AND`, `NOT`, parentheses.** Not in v1.0.
- **Keeping cursor token version 2.** Rejected (decision 10): it keeps tokens for text without OR valid, but a token
  for text holding `OR` would page another ranking without an error.
