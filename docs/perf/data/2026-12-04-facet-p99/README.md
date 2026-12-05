# Raw data of `docs/perf/2026-12-04-facet-p99.md` (ROADMAP 15.2.42, 15.2.41)

Taken from the session's scratch directory on the 15.2.8 machine (`/tmp/persia-wave8/t42/out/`). Everything here is
text; `scripts/` holds the scripts and the scratch patches that ran them (none of the patches committed to the
engine). Nothing in this directory is a product claim (BENCHMARKS.md §1, §12). The `perf.data` records, their
`perf script` outputs (300–490 MB each) and criterion's baseline directories are left out.

| file | backs | content |
|---|---|---|
| `machine-state.log` | all | every read of the profiling state (governor per CPU, `perf_event_paranoid`, `kptr_restrict`, load, temperatures) with its time and what it preceded or followed: 597 reads, all `12 performance`, 1, 1 |
| `binaries-*.sha256` | all | the binaries that ran. Adapters: `base` (`76f6146`, plain, `fp-base` frame-pointer), `w1`/`w2`/`w3` (working-tree steps), `knob`, `h42` (`d56316e`), `hf` (`3800161`), `hf2` (`cb8390e`, the head; it equals `hi`, its working tree before the commit), `hg`, `hi`, `s4`, `s4f`, `s4g`, `s4i`. Bench binaries: `base`, `head`, `s4`, `h2`, `c2`, `h4`, `h5`, `hf`, `hf2`, `s4f`; `hf` and the `blocks` bench of `hf2` are copies of builds whose trees equal theirs, noted in the files |
| `perf/<build>-<query>-fp-r<run>.splitb.txt` | §2, §3, §5, §8 | each frame-pointer record split by `scripts/split42b.awk` (total cycles on the first line, then each part's share); builds `before` (the base), `w1`, `w2`, `w3`, `h42`, `hf2` |
| `perf/grouped.md` | §2, §3, §5 | the splits grouped in cycles (`scripts/group42.sh`) for `before`, `w1`, `w2`, `w3`, `hf2` |
| `alone/rec42-<build>.out`, `alone/*-alone-r*.json` | §5 | each heavy query alone (20 passes after 1 warm-up, twice): p50, p99, mean per build, and the records' exit statuses |
| `rows/knob.out`, `rows/*.json` | §3 | the knob sweep (`scripts/knob42.sh`, context: its first configuration started at load 4.47) |
| `rows/ab1.out` … `rows/ab5.out`, `rows/ab*/` | §3, §6, §7 | the rows' A/Bs, alternating forward then reverse: `ab1` base / w2 / w3 (`facet` and the heavy queries); `ab2` base / `h42` / `s4`, `ab3` base / `hf` / `s4f`, `ab4` base / `hg` / `s4g`, `ab5` base / `hi` / `s4i` (`facet`, `sorted` and the heavy queries, `scripts/ab42b.sh`) |
| `bench/<bench>-<baseline>.log`, `bench/table.txt` | §6 | the criterion runs (`scripts/bench42.sh`): `t42-base` and `t42-base2` (the base), `t42-head` (`d56316e`), `t42-s4`, `t42-final` (`3800161`), `t42-final2` (`cb8390e`); the table of means per baseline. `bench/for_block-fast*.log`: the scratch unpack runs of §3 (context) |
| `benchab/tables.txt`, `benchab/*.out` | §6, §7 | the regression A/Bs: `criterion-ab1` base / `h2` / `c2` (`c4bf871`, no format change); `ab2` base / `d56316e` (its build was labelled `h3`, its patch empty); `ab3` base / `h4` (`822064b`); `ab4` base / `h5` (the tree of `3800161`) / `c2`; `abalign` aligned base / `h2`; `ab5` base / `hf2` plain and `ab5-align` aligned; `ab6` aligned `sort_price` with a clean base binary; `criterion-s4` `hf` / `s4f` |
| `benchab/binaries-align*.sha256` | §6 | the aligned bench binaries (`-C llvm-args=-align-all-functions=6`); `bench-keyword_columns-base-align` of `align2` is the one built in a target directory seeded from the head's (not used), `-base-align2` its rebuild |
| `nkc/<build>-r<run>.self.txt` | §6 | `perf report --sort sym` of `segment_columns/numeric_key_cursor` (criterion `--profile-time 6`) at the base, `h2` and `h4` |
| `sorted/<build>-r<run>.self.txt` | §6, §7 | `perf report --sort sym` of the `sorted` row (100 or 60 passes) at the base, `hf`, `s4f`, `hg`, `s4g`, `w1`, `w2`, `w3`, `hi`; the `-x` files are the second of two alternating runs each (the first was overwritten), their latencies in the first line |
| `nm-forbuf.txt` | §6 | addresses and sizes of the `ForBuf` and `ForColumn` functions in the segment bench at the base and at `h2` |
| `text-sizes.txt`, `unpack-groups-sizes.txt` | §4 | `size` of the base, `w1`, `w3` and head adapters; the 63 `unpack_groups` instances' sizes |
| `mut/results.txt`, `mut/mutants.txt` | §4 | each mutant, the tests that caught it, and its diff |
| `compare/` | the compare report | `rows.txt` (`docs/perf/data/2026-12-04-column-lookups/scripts/rows.sh` over the four results files), the binaries' SHA-256, `git status` before and after, the run ids |
| `scripts/` | all | the scripts (`rec42.sh` records, `split42b.awk` and `group42.sh` the splits, `names42.awk`, `chains42.awk`, `leaves42.awk` the helpers that tuned them, `knob42.sh`, `ab42.sh`, `ab42b.sh`, `bench42.sh`, `benchab42.sh`, `benchab5.sh`, `benchs4.sh`, `ab-align42.sh`, `bench-table.sh`, `build-*.sh`, `compare42.sh`, `timing1-3.sh`, `mut42.sh`) and patches: `knob42.patch` (the switches), `block-path.diff` (the slice reader's first form), `wip1.diff` / `wip2.diff` (the working tree at `w1`), `s4*.patch`, `h*.patch`, `width64.patch`, `base-bench-widths.patch` (the bench's two widths on the base, for its `for_block` run) |

Two slips in the session, kept visible:
- `mut42.sh` first restored a mutated file with `git checkout`, which also dropped an uncommitted edit. The `h3`
  bench build therefore ran the committed `d56316e`, and is labelled as such (`criterion-ab2-was-h3-is-d56316e`); the
  script now restores from its own copy.
- The aligned base `keyword_columns` binary was first built in a target directory copied from the head's. Cargo
  trusts mtimes, so it could keep head artifacts; it was rebuilt from the base's own aligned directory
  (`-base-align2`), and that A/B is `criterion-ab6`.
