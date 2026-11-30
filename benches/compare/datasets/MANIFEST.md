# Dataset manifest: MS MARCO passage ranking

The primary corpus of the comparison harness (ROADMAP 15.1.1; BENCHMARKS.md §6.2, §6.4, §6.5). Nothing below is
stored in git except this file and the checksum lists. The data lives under the git-ignored
`benches/compare/data/`.

> **Licensing flag: read before running.** The MS MARCO terms allow **non-commercial research purposes only**.
> Using the data accepts them, and no license to the passages is granted. Persia DB is an open-source project, and
> this harness serves an internal engineering decision about a product. Whether that counts as "non-commercial
> research" is a legal question this manifest does not answer. The publisher's own terms say to "undertake your
> own independent legal review" for "use of the dataset or any research outputs in your products or services".
> Until a maintainer decides, results from this corpus stay **internal**. They are never redistributed and never
> published (BENCHMARKS.md §1, §12 already forbid publishing them, for other reasons). `datasets/fetch.sh`
> refuses to download without `--accept-msmarco-terms`, so a person makes that call each time. The maintainer's
> decision for the internal use is recorded below ("Decision", ROADMAP 15.1.12); everything it leaves out still holds.

## Identity

| Field | Value |
|---|---|
| Dataset id | `msmarco-passage-v1` |
| Publisher | Microsoft, MS MARCO ([microsoft.github.io/msmarco](https://microsoft.github.io/msmarco/)) |
| Version | Passage ranking collection as published in 2018 (archive member dated 2018-11-29). Served files `Last-Modified: Thu, 09 Nov 2023` (the 2023 host move; same files). |
| Host | `https://msmarco.z22.web.core.windows.net/msmarcoranking/`. The old `msmarco.blob.core.windows.net` host answers `409 Public access is not permitted` since the move. |
| First fetched | 2026-11-28 |

## Upstream files (SHA-256 at first fetch)

The checksums were recorded at the first fetch (trust on first use). The publisher lists no SHA-256. `fetch.sh`
verifies every later fetch against `msmarco-passage.sha256`.

| File | URL | Bytes | SHA-256 |
|---|---|---|---|
| `collection.tar.gz` | `…/msmarcoranking/collection.tar.gz` | 1,035,009,698 | `70667529e474322327d6441c8f7b621f2a805a7f6220897d9f80e5a8294bd62e` |
| `queries.tar.gz` | `…/msmarcoranking/queries.tar.gz` | 18,882,551 | `05e4c62c9c8520cd695725340d4c990627fd1a92eb8a71b88e3c746031ba6de8` |
| `qrels.dev.small.tsv` | `…/msmarcoranking/qrels.dev.small.tsv` | 143,300 | `ddc607dbe7b748d7168e8675a242f0811d47febaa2e69d3af09d7ab249c68d7e` |

The files extracted from them are pinned in `msmarco-passage.extracted.sha256`:

| File | Lines | SHA-256 |
|---|---|---|
| `collection.tsv` (`pid \t passage`) | 8,841,823 passages | `86e0c5820be6b22280337a67e54cbb626645453d9ac3c377bac45abb81c5653d` |
| `queries.dev.tsv` (`qid \t text`) | 101,093 queries | `757b7e935ff46728be84cbf7d195c3e6ae479d6449d92bbb87b09fe56bebf5ee` |

`qrels.dev.small.tsv` holds 7,437 judgments for 6,980 queries over 7,433 distinct passages, all grade 1. These are
the official dev qrels: human judgments, so nDCG, MRR and recall may be computed on them (BENCHMARKS.md §6.2).

## License

| Field | Value |
|---|---|
| SPDX | none: custom terms, not an open license |
| Terms | [microsoft.github.io/msmarco](https://microsoft.github.io/msmarco/), "Terms and Conditions". Repeated in [github.com/microsoft/msmarco README](https://github.com/microsoft/msmarco/blob/master/README.md) |
| Read on | 2026-11-28 |
| Summary of the terms | "intended for non-commercial research purposes only"; "made available free of charge without extending any license or other intellectual property rights"; "provided as is"; Microsoft "may not own the underlying rights in the documents"; "By using any of these datasets you are automatically agreeing to abide by these terms"; rights end on violation. The website also shows an "I agree" step before its links. The direct file URLs above do not enforce it. |
| What this harness does | Downloads to a local, git-ignored directory. Runs the comparison locally. Writes results that are internal only. |
| Redistribution | **No.** Not the archives, not the canonical JSONL, not excerpts. Only URLs, checksums and counts are committed. |
| Publishing aggregate results | **Not allowed by this harness** (BENCHMARKS.md §1, §12: no publication before M0–M15). Separately, the terms are silent on publishing aggregate metrics. Research papers do publish them, but this project is not clearly "non-commercial research". **Flag: legal review before any external use, internal decisions included if the project's status requires it.** |
| Commercial artifacts | The corpus must never ship in a commercial artifact (BENCHMARKS.md §6.4). |

## Decision (ROADMAP 15.1.12)

Decision (2026-11-29, maintainer): the harness's use is an internal engineering evaluation of persia's own engine: the corpus is downloaded locally, never redistributed, never shipped in any artifact, and its results are never published. The maintainer reads that as within the non-commercial research terms. Publishing numbers, shipping the corpus or any commercial use is outside this decision and needs legal review first. fetch.sh keeps requiring --accept-msmarco-terms.

## Canonical tiers

Produced by `compare prepare --seed 20261128` (deterministic: the same inputs and seed give the same bytes), then
`compare gen-queries --seed 1 --per-kind 200`. Pins: `checksums/<tier>.sha256`. `compare run` refuses to start on
any mismatch.

| Tier | Documents | Judged passages included | Planted | `corpus.jsonl` SHA-256 | `queries-1.jsonl` queries |
|---|---|---|---|---|---|
| `200k` (dev) | 200,000 | 7,433 (all) | 64 | `81f68938…34511e3ef` | 1,765 |
| `500k` | 500,000 | 7,433 (all) | 64 | `3bcd975d…dbc52828c` | 1,756 |
| `1m` (only if RAM allows, README.md) | 1,000,000 | 7,433 (all) | 64 | `514333ab…881f67e3` | 1,744 |

`relevance.jsonl` is the same in every tier: the 6,980 judged dev queries with their qrels, SHA-256
`034cac43247a0bca36c767a5aa736cf9632cb4f2ed97569dd8e206813359e1d0`.

**Selection.** A tier holds every passage judged in `qrels.dev.small.tsv`. It is filled with the other passages in
ascending order of `splitmix64(seed ^ splitmix64(pid))`, written in pid order, with the planted documents spread
evenly through the file. The tiers nest: 200k ⊂ 500k ⊂ 1M. Keeping every judged passage keeps the qrels valid on
a subsample. It also makes nDCG higher than on the full collection, because the distractors are subsampled. That
is the same for every engine, so the comparison holds, but the absolute values are not MS MARCO leaderboard
numbers and are never reported as such.

**Preprocessing** (BENCHMARKS.md §6.6), done once by `compare prepare`:
- Passage text is kept byte for byte. No HTML stripping was needed. `collection.tsv` has no invalid UTF-8
  (`lossy_lines: 0` in every tier's `prepare.json`).
- `id` is the MS MARCO pid as a string.
- `category` (12 values), `year` (1990–2025) and `popularity` (0–998, skewed) are **synthetic**, a stable hash
  of the id, so the filtered, sorted and facet rows have the same values on every engine. MS MARCO has no such
  fields. Selectivity of a `category` filter: 8.24%–8.41% per value (200k), 8.28%–8.40% (500k), 8.29%–8.37% (1M).
  `prepare.json` records each value.
- Relevance query text: letters, digits, apostrophes and spaces only, lowercased (`clean_query_text`). MS MARCO
  questions contain `?`, `-`, `:` and quotes that some engines parse as syntax. The cleaned string is what every
  engine receives.

**Planted terms** (BENCHMARKS.md §3.2 layer 2). Documents `planted-0000` … `planted-0063` each hold one token
found in no passage of any tier (`prepare` checks that and fails otherwise). The correctness pass requires an
exact query for each token to return exactly its document. The tokens are consonants only, so no stemmer or
stopword list changes them:

`qzffcqzzsq`, `qzdcqkfkkh`, `qzjtznggsv`, `qzwfwxpxns`, `qznmmfjnfc`, `qzjrfvnbsq`, `qzgxnrhhxf`, `qzxdxnxtmx`,
`qzrzjkshwx`, `qzpddbxcrj`, `qzqzkfmbbm`, `qztrrkfgkf`, `qzdpfrctmn`, `qztcnxrzbz`, `qzhccjbwzs`, `qzpbpsmrqt`,
`qzhksswwgr`, `qzzrngpghj`, `qzjkrxzdwj`, `qzvdhfvfcj`, `qzvphspvds`, `qzrrghzdcm`, `qzbwzqxnkp`, `qzxqwvpnqv`,
`qzhptxvgvd`, `qzhsrhzvwn`, `qzbwjdmdbj`, `qzxbptxqxx`, `qzvjndhxqw`, `qzpwbgdftc`, `qzrxzdddqj`, `qzkmfvxtsd`,
`qzxgxcmpqm`, `qzzxqdrzkz`, `qzfsvvxtdz`, `qzvjxfhwbz`, `qzsjzctxvs`, `qzbdxgwthq`, `qzpsdnfzwx`, `qzmwcwqhxh`,
`qzcbwsbswv`, `qzchmfvzjx`, `qzhqfknrnk`, `qzpvgbjhmh`, `qztcvkcdpr`, `qzzgzrmgxw`, `qzjmmmdcfd`, `qzjcbsswgv`,
`qznhdqqgzr`, `qzbxhgwqvn`, `qzmfkjwxsf`, `qzvpzjpvzf`, `qzbrgpqhmb`, `qzswhtzfcs`, `qzqsnjwtvz`, `qzczchpmzg`,
`qznxffnsgq`, `qzbdspkpdc`, `qzpbhpjmjt`, `qzbxddnrkr`, `qzxcqdgwnw`, `qzzqxtdkdf`, `qzqgwnprkm`, `qzvgswzbdf`.

## Queries

`compare gen-queries` builds every timed row from a source document drawn by a seeded PRNG (SplitMix64; the same
seed gives the same file). The source document is the ground truth.

| Row | Built as | Per tier |
|---|---|---|
| `term` | one content word (4–14 letters, not a stopword) | 200 |
| `and`, `or` | 2–3 distinct content words | 200 each |
| `phrase` | two adjacent all-letter words, no stopword | 200 |
| `filtered` | one word, `category` = the source's | 200 |
| `sorted` | one word, `popularity` descending | 200 |
| `facet` | one word, facet `category` (size 10) | 200 |
| `typo` | two words, one (5–12 letters) with a seeded edit (substitute, delete, insert or transpose; never the first letter), and the edited word in no passage | 200 |
| `overconstrained` | two words of the source and a word from another passage, kept only when no passage holds all three (by plain words) | 165 (200k), 156 (500k), 144 (1M) |
