# Raw data of `docs/perf/2026-12-03-short-lists.md` (ROADMAP 15.2.37)

| file | content |
|---|---|
| `short-lists-t37-2026-12-03T205545-r1.txt`, `-r2.txt` | the two runs of `tests/search_counters.rs::short_lists_on_the_200k_index` (release, `test-hooks`) on `profile-persia-t33-after` with the tier's `queries-1.jsonl`; identical byte for byte |
| `short-lists-review-check.txt` | a check after the range review added an assert (the loose bound equals the matcher's `max_score` on every `term` view): the same tables as the two runs, not a third run |
| `binaries-t37.sha256` | SHA-256 of the test binary both runs used |
| `machine-state.log` | the profiling state read before and after each run (the session's full log: `docs/perf/data/2026-12-03-skip-entries-cache/machine-state.log`) |

Nothing here is a product claim (BENCHMARKS.md §1, §12).
