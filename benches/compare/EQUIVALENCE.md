# Equivalence configuration

How each engine is asked to do the same work (BENCHMARKS.md §3.1, §3.7, §3.9, Appendix C). One shared definition
lives in `crates/compare-core/src/schema.rs`. Each adapter maps it onto its engine, and every knob it sets is listed
here and in every results file (`engines.<name>.knobs`). Where an engine cannot match the definition, the gap is
stated, not hidden.

## Shared analyzer

persia's `en@1` chain (SPEC §6.3.3) is the definition. The stopword list is persia's
(`persia_analysis::ENGLISH_STOPWORDS`, the classic 33 words), passed verbatim to every engine.

| Step | Definition | persia | Tantivy 0.27.0 | Meilisearch v1.58.0 |
|---|---|---|---|---|
| Tokenizer | UAX#29 words | `standard` (UAX#29) | `SimpleTokenizer`: splits on every non-alphanumeric character. **Differs** on apostrophes (`don't` → `don`, `t`) and on joiners such as `3.14` | charabia (default). **Differs** |
| Normalize | NFKC | `nfkc` | none. **Differs** only on compatibility characters | charabia normalizer |
| Lowercase | yes | `lowercase` | `LowerCaser` | yes |
| Apostrophes | `’` → `'` | `apostrophe` | n/a (the tokenizer splits on both) | n/a |
| Stopwords | persia en list | `stop` (English) | `StopWordFilter::remove(<persia list>)` | `stopWords: <persia list>` |
| Stemmer | Snowball English (Porter2) | `stem` (`english`, Snowball 3.1.1) | `Stemmer(English)` (rust-stemmers, Snowball English) | **none**: Meilisearch does not stem |
| Fold | diacritics to ASCII, after stemming | `fold` | `AsciiFoldingFilter` | charabia folds |
| Long tokens | 255 bytes | `guard`: **truncated** | `RemoveLongFilter(256)`: **dropped** | engine limit |

Query words pass through the same chain at query time on every engine. Tantivy's adapter runs the index analyzer
over each query word and builds term queries from the result. persia and Meilisearch analyze `q` themselves. The
generator draws query words from all-letter whitespace tokens only, so the tokenizer differences above do not
reach the query side. They do apply to indexed text: a passage word joined by punctuation (`e-mail`, `don't`) can
become different terms per engine, so a query word can match slightly different documents. The correctness pass is
unaffected (planted tokens are plain consonant strings).

## Durability parity (BENCHMARKS.md §3.9)

The bulk load is batches of `--batch` documents (default 10,000). Every batch ends in a durable acknowledgement
inside the timed interval.

| Engine | Per batch | Synced before it returns |
|---|---|---|
| persia | `Collection::put_batch` then `Db::commit` | `put_batch` syncs the WAL once (`Durability::Fsync`, set explicitly). `commit` flushes the memtable to a segment and publishes the manifest, synced (SPEC §8) |
| Tantivy | `add_document` × batch then `IndexWriter::commit` | segment files and `meta.json` are fsynced by `commit` |
| Meilisearch | `POST /documents` (one task), then wait for the task to be `succeeded` | LMDB commits the task's transaction. **Not verified by this harness.** Re-read the pinned version's documentation before relying on it |

persia's `commit` per batch is chosen for symmetry with Tantivy, where durability needs a commit and every commit
publishes a segment. Without it persia would flush at its 64 MiB memtable bound instead (SPEC §8.2). Both are
durable. This choice makes both engines publish a segment per batch.

## Segment parity before query timing

Segment count changes query cost on both engines. The protocol:

1. After the load, persia closes (joining its merges; its tiered policy, SPEC §8.5, decides the count). The
   adapter reads the count with `persia stats --json` (the repository's CLI, `--persia-cli`). The correctness pass
   reports it, and the driver passes it to Tantivy as `target_segments`.
2. Tantivy waits for its merge threads (`wait_merging_threads`, LogMergePolicy defaults during the load). If it
   has more segments than the target, the adapter merges its smallest `n − target + 1` segments into one
   (`IndexWriter::merge`, `NoMergePolicy` meanwhile), leaving exactly `target`. If it has fewer, it is left as is.
   Splitting is not possible, and both counts are recorded (`segments.after_load`, `segments.at_query`).
3. Meilisearch has no segment notion that is exposed (LMDB). Nothing is done.

## Rows and their mapping

| Row | persia request (SPEC §7.1.4) | Tantivy | Meilisearch |
|---|---|---|---|
| `term`, `and` | `q` words, `relax: false` | `TermQuery` / `BooleanQuery` Must | `matchingStrategy: all`, typo off |
| `or` | `q` words joined by ` OR ` (one OR group, SPEC §7.1.1; a bare `OR` word quoted), `relax: false` | `BooleanQuery` Should | **unsupported**: `last`/`frequency` drop words, not OR |
| `phrase` | `q: "\"a b\""`, positions on | `PhraseQuery` | `q: "\"a b\""` |
| `filtered` | `filter: {"term": ["category", c]}` (hard, not relaxed) | Must + `ConstScoreQuery(TermQuery(category), 0)` | `filter: category = "c"` |
| `sorted` | `sort: [{"field": "popularity", "order": "desc"}]` | `TopDocs::order_by_fast_field::<i64>(popularity, Desc)` | `sort: ["popularity:desc"]` |
| `facet` | `facets: [{"field": "category", "size": 10}]` | terms aggregation, size 10, beside `TopDocs` | `facets: ["category"]` |
| `typo/<exact variant>` | `relax: false` | `plain`: Must of terms | `exact`: typo off |
| `typo/<relaxed variant>` | `relaxed`: collection relaxation defaults (cascade on, fallback included) | `fuzzy`: Must of `FuzzyTermQuery`, distance 1 (4–7 chars) / 2 (≥ 8), transposition 1, on the analyzed term | `typo`: `typoTolerance.enabled: true` |
| `overconstrained/*` | as `typo` | as `typo` | as `typo` |
| relevance | `fill10`: `relax: {min_results: 10, fill: true}`; `default`: collection defaults | `or`: Should (BM25 baseline); `and`: Must | `matchingStrategy: last`, typo on |

Every row asks for the top 10 (`K`), scored unless sorted, and fetches the id only: persia `projection: "none"`,
Tantivy the stored `id`, Meilisearch `attributesToRetrieve: ["id"]`. Ranking: persia BM25F with `k1` 1.2 and `b`
0.75 set explicitly, field boost 1. Tantivy BM25 with its fixed `k1` 1.2 and `b` 0.75. Meilisearch ranking rules
(not BM25). Score vectors are not compared. Quality is compared on qrels.

## Knob table

Every knob the adapters set, with its value. The same table is written into each results file from the adapters'
own `info` (`compare` binaries print it with `adapter-<engine> info`).

### persia (embedded; git SHA of the run)

| Knob | Value | Why |
|---|---|---|
| `OpenOptions::durability` | `Fsync` | acknowledged write survives power loss (SPEC §8.2.1); set although default |
| write path | `put_batch` + `Db::commit` per batch | durability parity, above |
| `body` | `text`, analyzer `en@1`, `positions: true`, `k1` 1.2, `b` 0.75, boost 1.0, stored | shared schema |
| `category` | `keyword`, `facet: true` | filter and facet |
| `year`, `popularity` | `i64` | range filter, sort |
| `relax` (exact rows) | `false` | typo tolerance off (BENCHMARKS.md §7.4) |
| `relax` (relaxed variant) | collection defaults: enabled, `min_results` 1, levels `default`, fallback `static_rank` (recency without a static rank), `budget_ms` 50, expansion cap 50 | SPEC §7.6; the fallback level shows in `levels` |
| `relax` (relevance `fill10`) | `{"min_results": 10, "fill": true}` | DECISION.md rule 3 |
| `proximity` | `false` | default (ADR-0036) |
| `projection` | `"none"` | id only |
| memtable, merge threads, block cache, mapped reads | defaults | SPEC §8.2, §8.5, §10.6; recorded so a default change is visible |

### Tantivy `=0.27.0`

| Knob | Value | Why |
|---|---|---|
| `Index::writer` heap | 256 MiB total, split over `min(cores, 8)` threads | Tantivy indexes with several threads. persia's write path is one writer. That is each engine's design, recorded, not equalized |
| merge policy | `LogMergePolicy` default during the load; `NoMergePolicy` for the parity merge | segment parity |
| `IndexWriter::commit` | after every batch | durability parity |
| `body` | `TextOptions`, tokenizer `shared_en`, `WithFreqsAndPositions`, stored | shared schema |
| `id` | `STRING \| STORED` | lookup and hit ids |
| `category` | `STRING \| FAST` | filter and terms aggregation |
| `year` / `popularity` | `i64 INDEXED \| FAST` / `i64 FAST` | range filter / sort |
| BM25 | `k1` 1.2, `b` 0.75 (constants) | — |
| reader | `ReloadPolicy::Manual`, reloaded after the parity merge | every query sees the whole committed corpus |

### Meilisearch v1.58.0 (`sha256:cee0d2e3…dffe7e`; BENCHMARKS.md §4.3 only)

| Knob | Value | Why |
|---|---|---|
| image | `getmeili/meilisearch:v1.58.0@sha256:cee0d2e31191594ff8e1651eb144aabd95b389a0bc3532327ecfb9ed91dffe7e` | pinned by digest |
| container | `mem_limit: 8g`, CPUs unlimited, loopback port 7700, data bind-mounted to `data/meili` | explicit memory limit |
| `MEILI_ENV`, `MEILI_NO_ANALYTICS` | `development`, `true` | loopback only, no master key |
| `searchableAttributes` | `["body"]` | — |
| `filterableAttributes` / `sortableAttributes` | `category`, `year` / `popularity` | — |
| `stopWords` | persia en list | shared list |
| `typoTolerance.enabled` | `false`, `true` only while the typo variant runs (switched between groups of searches, untimed) | BENCHMARKS.md §5 |
| `matchingStrategy` | `all` (rows); `last` (relevance) | AND rows / Meilisearch's own default for questions |
| `rankingRules` | defaults | — |
| `pagination.maxTotalHits` | 1000 | the window is 10 |
