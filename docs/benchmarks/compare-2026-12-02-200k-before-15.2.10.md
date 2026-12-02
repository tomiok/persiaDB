# Comparison run 2026-12-02, 200k tier, persia before ROADMAP 15.2.10 (eligible; the "before" row of 15.2.10)

> **Eligible run (`eligible: true`): governor `performance`, quiet machine, no `--allow-noisy`, 5 measured
> repetitions, ten disturbed sets discarded and run again (the protocol's rule, below), both correctness passes
> green.** ROADMAP 15.2.32: the row 15.2.10's DoD was missing, persia at `560ff74` (PR #150, the harness itself,
> the last commit of `main` before #151 landed 15.2.10's calling-thread threshold and 15.2.19's block scoring),
> built in a detached worktree with its own target directory, run on the 15.2.8 machine with the same pins, data
> and protocol as every eligible row since `2026-11-30-200k-7f3fdd271b5b`. Measurement only: no code changed.
> Internal, single desktop, not publishable (BENCHMARKS.md §1, §12; `benches/compare/README.md`). Nothing here is
> a product claim.

| Field | Value |
|---|---|
| Run id | `2026-12-02-200k-560ff741fe2c` |
| persia | `560ff741fe2cb215a599f095fa7dc273c3cb1cb1` (the harness's `git_sha`, read from the worktree `/home/tomasito/dev/persia-wt/before-15.2.10`, `git worktree add --detach … 560ff74`; `git status --porcelain` empty, no `-dirty`) |
| Harness | the harness at the same commit (`benches/compare` at `560ff74`: the run protocol, the eligibility block and the `--data`/`--work`/`--results` flags are all in #150), built in the worktree's own `benches/compare/target`; `persia-cli` at `560ff74` from the worktree's `target/release/persia` (the default `../../target/release/persia`) |
| Tantivy | `=0.27.0` (`benches/compare/Cargo.toml` and `Cargo.lock` at `560ff74` pin the same version as the head) |
| Results file | `benches/compare/results/2026-12-02-200k-560ff741fe2c.json` in the checkout that holds the pinned data (`/home/tomasito/dev/persia-wt/perf-batch1`), SHA-256 `13c5224f4351beca019559a85399775b2b8f407595c3847df3374d236d60375b` (git-ignored; the list below checks the raw files) |
| Command | `cd /home/tomasito/dev/persia-wt/before-15.2.10/benches/compare && ./target/release/compare run --tier 200k --engines persia,tantivy --data <pinned>/data/msmarco --work <pinned>/data/work --results <pinned>/results --quiet-wait 1800` (the `just compare 200k` run line with the pinned data and the results directory as absolute paths, as the `5d9b56c` run; `--quiet-wait` raised from 300 s because the session's builds had just finished). Builds through the session's serialized cargo wrapper (`CARGO_BUILD_JOBS=2`, a `systemd-run` scope capped at 16 GiB): `cargo build --release -p persia-cli` (1 m 09 s) and `cargo build --release --manifest-path benches/compare/Cargo.toml --workspace` (3 m 07 s), both in the worktree |
| Wall time | 2 130 s (01:39:04 to 02:14:34 local), the ten discarded sets and their re-runs included |
| Governor | `performance` on every CPU; `kernel.perf_event_paranoid` 1, `kptr_restrict` 1: the profiling state, read back, never changed (nothing in the session ran as root). The reads (`cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor \| sort \| uniq -c`, `/proc/sys/kernel/perf_event_paranoid`, `/proc/sys/kernel/kptr_restrict`): 01:26:17 by hand at the session's start: `performance` (cpu0), `1`, `1`; 01:37:06 by the session's state script, all CPUs: `12 performance`, `1`, `1`; 01:39:03 by the same script just before `compare run`: `12 performance`, `1`, `1`; 02:14:34 right after it returned: `12 performance`, `1`, `1` (`docs/perf/data/2026-12-02-term-p99/machine-state.log`). The run's own `env.governor`: `["performance"]` |
| Load before the run | 3.41 (1-minute) when `compare run` started, the session's builds having finished 3 minutes before; the driver waited for it to fall below 1.0 (0.98 at the first trial's start, its `before.load`); no cargo, rustc or adapter process; CPU 71–81 °C (`k10temp`), a warm machine after the builds |
| Segments at query time | persia 6 in every repetition; Tantivy merged to 6 in every repetition |
| Discarded sets | **ten**, the most of any eligible run: repetition set 0 twice (persia: other processes 0.74 cores; tantivy: CPU sensor 90.2 °C), set 3 three times (tantivy 0.53 and 0.52 cores; persia: sensor 91.0 °C), set 4 three times (tantivy 0.50 and 0.57 cores; tantivy: sensor 90.2 °C), set 5 twice (tantivy 0.51 and 0.52 cores). Each set was run again at once and kept on a clean try within the protocol's 3 retries (README "Run protocol" 7); the discarded tries stay in the results file (`discards`) and in `results/raw/`. Two disturbances, not one: the desktop's own processes read 0.50–0.74 cores (the limit is 0.5; the same desktop read 0.67 once in the `5d9b56c` run), and the CPU reached the 90 °C alarm three times (a warm night after the builds; the `5d9b56c` run started at 62 °C, this one at 81). `eligible` stays `true`: the protocol discards and retries; the kept sets passed both checks |
| Load outlier | repetition 3, persia: indexing 3 770 docs/s (the other measured repetitions 16 304 to 17 024; the warm-up 16 681) with one commit of 1 500.2 ms (`commit.max_ms`; 340–370 in the others) and an index of 92 864 992 bytes against 81 739 400 in every other repetition (the slow commit's segments merged into another shape, 6 segments still); the disturbance check did not fire, the set is kept, the medians are unaffected. The same SATA SSD stall as in `7f3fdd2`'s repetition 5 and `5d9b56c`'s repetition 5 (for 15.2.16). Its query rows: `term` 0.525 / 1.439 ms, `and` 0.394 / 0.912, within or at the edge of the others' ranges |

## 15.2.10's `term` and `and` rows, before and after (warm, medians of 5 measured repetitions, Tantivy's row of each run beside it)

| Row | **before**: this run, `560ff74` (persia p50 / p99 ms) | Tantivy, this run | ratio before | **after**: `2026-11-30-200k-7f3fdd271b5b`, `7f3fdd2` (`docs/benchmarks/compare-2026-11-30-200k.md`) | Tantivy, that run | ratio after | change persia p50 / p99 |
|---|---|---|---|---|---|---|---|
| `term` | **0.528 (0.525–0.537) / 1.440 (1.396–1.525)** | 0.089 (0.087–0.089) / 0.133 (0.127–0.135) | 5.9x / **10.8x** | 0.445 (0.443–0.456) / 0.712 (0.696–0.730) | 0.085 (0.084–0.087) / 0.124 (0.123–0.125) | 5.2x / 5.7x | **−16 % / −51 %** |
| `and` | **0.405 (0.394–0.406) / 0.878 (0.863–0.912)** | 0.081 (0.081–0.084) / 0.250 (0.227–0.254) | 5.0x / 3.5x | 0.361 (0.359–0.378) / 0.822 (0.807–0.867) | 0.078 (0.078–0.080) / 0.227 (0.222–0.252) | 4.6x / 3.6x | **−12 % / −7 %** |

Each ratio divides by its own run's Tantivy row. Tantivy's rows of the two runs are within 4–10 % of each other
(`term` p50 0.089 against 0.085, p99 0.133 against 0.124; `and` 0.081 / 0.250 against 0.078 / 0.227): two days apart,
the same machine, the day's warmth on this side (the `5d9b56c` run of 2026-12-01 read Tantivy `term` at 0.087 /
0.128). The persia change is far outside that: `term`'s p99 halved (1.440 → 0.712 ms) and its p50 fell 16 %;
`and` fell 12 % at p50 and 7 % at p99.

**What the before/after pair carries, and what it cannot separate.** `7f3fdd2` (#151) landed 15.2.10's
calling-thread threshold **and** 15.2.19's block scoring in one PR, so this pair is the two leaves' joint effect
on the harness's rows; 15.2.10's own share is in its microbench (`docs/perf/2026-11-29-term-and.md` §6:
`search_fixed_cost/term_rare/global/execute` 89.7 → 31.9 µs, the facade's request 108 → 43 µs), 15.2.19's in its
(`docs/perf/2026-11-29-single-term.md` §6: `search_top10/term` 480.5 → 136.8 µs, the per-posting cost 61.4 → 19.1 ns).
On the rows: a `term` query that stays on the calling thread saves the pool's dispatch (15.2.10, about 60 µs
then), and every long list is scored at a third of the per-posting cost (15.2.19), which is where `term`'s p99
halved: the p99 queries are the row's longest lists (`from`, `df` 41 235 over six views: `docs/perf/2026-12-02-term-p99.md`
§3), scored in full by both heads. The `and` row's smaller change is 15.2.18's reading: a conjunction decodes
blocks to score 0.6 % of its postings, so block scoring moves little of it, and most of its queries were already
cheap enough for the calling thread.

**15.2.10's DoD, read against this row.** Its `benches/compare` half asks for the `term` and `and` rows before and
after its fix as two eligible rows at the 200k tier on the 15.2.8 machine and pins: they now exist, this run
(`560ff74`, before) and `2026-11-30-200k-7f3fdd271b5b` (`7f3fdd2`, after), both `eligible: true`, quoted above
with their run ids. Its microbench half is met (`docs/perf/2026-11-29-term-and.md` §6). **What 15.2.10 still
lacks is area 1's exit**, which it owns: `term` and `and` p50 **and** p99 within 3x of Tantivy on an eligible
run. The latest eligible row, `2026-12-01-200k-5d9b56c7ef09`
(`docs/benchmarks/compare-2026-12-01-200k-after-15.2.26.md`), reads `and` 1.06x / 1.69x and `term` 0.99x /
**3.13x**: the exit is not met at `term`'s p99, so 15.2.10 stays `[ ]` and this report changes nothing in its
box; 15.2.30 (the `term` p99 finding, `docs/perf/2026-12-02-term-p99.md`) is where that number is worked. DECISION.md's
2x go line is untouched; this run's own verdict (NO-GO, `term` 10.8x, `facet` 5.6x) is the pre-batch state of the
engine, recorded for the before/after and not a verdict on the head. 15.2.8's note is not updated.

**Other rows of this run against `7f3fdd2`'s, for context** (the pre-batch head against the batch's root
profile head, the same two leaves between them): `phrase` p99 1.846 → 1.680 ms, `filtered` 1.057 → 0.981,
`sorted` 1.411 → 1.326, `facet` 2.269 → 2.053, `typo/relaxed` 1.651 → 0.833, `overconstrained/relaxed` 1.398 →
1.202 (the `7f3fdd2` numbers from `docs/benchmarks/compare-2026-11-30-200k.md`): every relaxing and single-term
row moved with `term`, as the block path and the calling thread reach them all. Indexing 16 559 docs/s against
16 924, index bytes 81 739 400 in both (the outlier repetition aside): the write path is the same at both heads. The
cold `term` row 0.542 / 1.289 against 0.456 / 0.736; the first query after the cold open 0.84 against 0.68 ms.

## SHA-256 of the results and raw files

`compare sha256 results/2026-12-02-200k-560ff741fe2c.json results/raw/2026-12-02-200k-560ff741fe2c/*` (the `560ff74`
harness binary, run from the checkout that holds the results):

```text
13c5224f4351beca019559a85399775b2b8f407595c3847df3374d236d60375b  results/2026-12-02-200k-560ff741fe2c.json
e1404a0579f97482aaff382008ab87673a2e42912ba01c4861cb001ebbd429b5  results/raw/2026-12-02-200k-560ff741fe2c/correctness-persia.config.json
75bd9119c3043c7f082b97ce36f4595f8180d19b9f104e58a137d9adacd96204  results/raw/2026-12-02-200k-560ff741fe2c/correctness-persia.json
3040f2230102ad0d7a898bb815ade8360f56382bf71538aeb49ad5389d9da1e5  results/raw/2026-12-02-200k-560ff741fe2c/correctness-tantivy.config.json
74046363504591216405ddb5da3aaebbc3be1d93c6d6400436dc02fa42e7323e  results/raw/2026-12-02-200k-560ff741fe2c/correctness-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try0-persia.config.json
80c0a8ab5b58f8c1c6258f5361c75457c2ffb20a9e62207e908d8464ed404bd4  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try0-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try0-tantivy.config.json
3ea23993f6ae2715589266ca2fdb9fbff22c62af79697c3e003e7e297469ba35  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try0-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try1-persia.config.json
d3e5dae57478f4c7ca2982caa557a9495771661ef7d926641ff08b824bbca781  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try1-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try1-tantivy.config.json
c510bc822d81ca8dec5ecb0c7e41d4201a768d7bded54b5dc4718241a294a8c9  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try1-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try2-persia.config.json
20b2e625a96a8053ce4484cb513fa74b1ac338e37b53ad976f4791a27cf97d1e  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try2-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try2-tantivy.config.json
7f3651e121b27f4e30ecc1de372b6f92813f9f49260fc0e4033ec4a007f50fbb  results/raw/2026-12-02-200k-560ff741fe2c/rep0-try2-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep1-try0-persia.config.json
51b1ffe58d25e92182764e65ee3ebd05c1259d497b978936c15b0b32694b5176  results/raw/2026-12-02-200k-560ff741fe2c/rep1-try0-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep1-try0-tantivy.config.json
f803ef0eb262dce349d1838421a4254811d2c44a7845e171659546134a457c1b  results/raw/2026-12-02-200k-560ff741fe2c/rep1-try0-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep2-try0-persia.config.json
ff470ff9a841dbae36d1133d6184ca552aae496ce06b700ea4afa94c187f02a5  results/raw/2026-12-02-200k-560ff741fe2c/rep2-try0-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep2-try0-tantivy.config.json
87b66dfb28408b409c9682ae7e24938f1cb13426856e5d3d652d400785e733a2  results/raw/2026-12-02-200k-560ff741fe2c/rep2-try0-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try0-persia.config.json
59abe00d6b40fa6753b58d921ccc7ab9616d35ff88bc60e046e91b2e431b9ca7  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try0-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try0-tantivy.config.json
3707721e107d20aaa79bc7d3fff6b1470e13269b3f69d2eea6ba9d9e220f2a43  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try0-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try1-persia.config.json
6bbb9b98d11648ea138fbb790f1a5093e7a76a262b28bb213af33bfb4ca7f694  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try1-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try1-tantivy.config.json
b12394109c11ea68f7c45c05cf7f1a6b5266111ab798b0086624462d92661b44  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try1-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try2-persia.config.json
b4abd90826f6673d5e12eb51d5449fa8b18f41dadcb00da67af4074ed9091b25  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try2-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try2-tantivy.config.json
2150ac5e12a1ca376608b159cf4801cd0c578515608b519b7928c41a5919c505  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try2-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try3-persia.config.json
47ecbeafbda5202df66c4aa0be6144e97e499ab85e0e2dbf58feb846f13292cc  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try3-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try3-tantivy.config.json
c62a2905b0e80565f3afd11e866d99d19c790944355e8bb8c5836b1eaa370fb0  results/raw/2026-12-02-200k-560ff741fe2c/rep3-try3-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try0-persia.config.json
30b75b1e13cab90b0b2026dcf2da15c797cd575934e6a81fd55f83408c496e97  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try0-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try0-tantivy.config.json
19d996624b37024d4174b39f1c202245a7311a87adb60926c98b10845a9859b0  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try0-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try1-persia.config.json
f23722abb033ce9a44fbfb15f0600fd8cbea7b9f9371b815ae3b279b90403b11  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try1-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try1-tantivy.config.json
4355b32196973ba653f64d5ad7a79ec376ce2afabde2afe634c8b58c4d683a1d  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try1-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try2-persia.config.json
a70d01e38a62e6685545710b35560b5e034c2be095360ec9d3726deb71a26271  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try2-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try2-tantivy.config.json
2c33351f7d97d966bb56f9b447819f6b3c28036a9e1a5f1f49c711a6518a8473  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try2-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try3-persia.config.json
c8ea661afe7bd20aea80675184869169192f7178f71305d069578ff26d88fccc  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try3-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try3-tantivy.config.json
fe71f8d38bd002c22c082fa6f47545a5f5faf7322e1f3ee6d5569dd6242929bc  results/raw/2026-12-02-200k-560ff741fe2c/rep4-try3-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try0-persia.config.json
09a3619d3c709e612515e6450cdef87cc3895a80f3503aa4f124ac77376b64bc  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try0-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try0-tantivy.config.json
5e409e90c1fedd0a97ac3956517db5a60a7e9409ed3f73ab408cae0a3decbc0c  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try0-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try1-persia.config.json
88e592835cf917f143dc73356ad470024e90c6a8ee630fc8434ceb0ac27f4718  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try1-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try1-tantivy.config.json
9426a5f88098a877e44d6b2278e947a19ad6f32ceca824a369e1ae3cbc361dd9  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try1-tantivy.json
9abe767275361def57294ba9be246bfdcef15082f56418eb2fd98dae6b6326af  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try2-persia.config.json
7c3f46e06d3cda0290dc79603c35c71912017c7d417e2c17ba1716d7a57dfd94  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try2-persia.json
1eaa473f6bf2087fd29508cd9e220c709b525b784002c9a61720ea25cf921b5d  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try2-tantivy.config.json
1f53407391f4f98d859b218fc422f2382568a9695a15f0b6bae482790ad90b5f  results/raw/2026-12-02-200k-560ff741fe2c/rep5-try2-tantivy.json
```

## The report (`compare report results/2026-12-02-200k-560ff741fe2c.json`, the `560ff74` harness)

# Comparison run `2026-12-02-200k-560ff741fe2c`

> internal, single desktop, not publishable. Not a claim (BENCHMARKS.md §1, §12).

## Verdict (DECISION.md)

```text
Run 2026-12-02-200k-560ff741fe2c (tier 200k) — internal, single desktop, not publishable
Note: not the decision tier of DECISION.md; this verdict is provisional.
  [no-go     ] query p99 `term`: persia 1.4400 (range 1.3960–1.5250, n=5) ms / tantivy 0.1330 (range 0.1270–0.1350, n=5) ms = 10.827x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `and`: persia 0.8780 (range 0.8630–0.9120, n=5) ms / tantivy 0.2500 (range 0.2270–0.2540, n=5) ms = 3.512x (go ≤ 2x, no-go ≥ 5x)
  [go        ] query p99 `phrase`: persia 1.8460 (range 1.8180–2.2850, n=5) ms / tantivy 0.9300 (range 0.8850–0.9820, n=5) ms = 1.985x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `filtered`: persia 1.0570 (range 1.0310–1.0790, n=5) ms / tantivy 0.4150 (range 0.4100–0.4230, n=5) ms = 2.547x (go ≤ 2x, no-go ≥ 5x)
  [in-between] query p99 `sorted`: persia 1.4110 (range 1.3790–1.6990, n=5) ms / tantivy 0.3080 (range 0.2790–0.3690, n=5) ms = 4.581x (go ≤ 2x, no-go ≥ 5x)
  [no-go     ] query p99 `facet`: persia 2.2690 (range 2.2410–2.2930, n=5) ms / tantivy 0.4070 (range 0.3960–0.4290, n=5) ms = 5.575x (go ≤ 2x, no-go ≥ 5x)
  [in-between] indexing throughput: tantivy 55808.9314 (range 53901.6321–59783.1686, n=5) docs/s / persia 16559.1988 (range 3769.6459–17023.5062, n=5) docs/s = 3.370x (go ≤ 2x)
  [in-between] nDCG@10: persia/fill10 0.5843 (range 0.5842–0.5843, n=5) vs tantivy/or 0.6521 (range 0.6519–0.6522, n=5): relative drop 10.40% (go ≤ 3.0%)
  [go        ] typo row `typo`: persia/relaxed: precision@10 0.1050 (range 0.1050–0.1050, n=5), zero-result rate 0.0000 (range 0.0000–0.0000, n=5); tantivy/fuzzy: precision@10 0.3500 (range 0.3450–0.3850, n=5), zero-result rate 0.1150 (range 0.1150–0.1150, n=5); tantivy/plain: precision@10 0.0100 (range 0.0100–0.0100, n=5), zero-result rate 0.9700 (range 0.9700–0.9700, n=5)
  [info      ] `or`: missing (persia unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal; tantivy has no value)
Verdict: NO-GO
```

## Warm query rows (embedded against embedded, BENCHMARKS.md §4.1)

Run `2026-12-02-200k-560ff741fe2c`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.528 (0.525–0.537) | 1.440 (1.396–1.525) | 1762 (1691–1765) |
| `term` | tantivy | 0.089 (0.087–0.089) | 0.133 (0.127–0.135) | 11470 (11366–11565) |
| `and` | persia | 0.405 (0.394–0.406) | 0.878 (0.863–0.912) | 2339 (2290–2346) |
| `and` | tantivy | 0.081 (0.081–0.084) | 0.250 (0.227–0.254) | 11001 (10830–11213) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.181 (0.175–0.182) | 0.459 (0.446–0.530) | 4933 (4837–5035) |
| `phrase` | persia | 0.513 (0.511–0.525) | 1.846 (1.818–2.285) | 1746 (1675–1774) |
| `phrase` | tantivy | 0.098 (0.094–0.101) | 0.930 (0.885–0.982) | 6264 (6174–6417) |
| `filtered` | persia | 0.618 (0.605–0.627) | 1.057 (1.031–1.079) | 1603 (1584–1633) |
| `filtered` | tantivy | 0.124 (0.120–0.125) | 0.415 (0.410–0.423) | 6844 (6744–6991) |
| `sorted` | persia | 0.885 (0.864–0.893) | 1.411 (1.379–1.699) | 1145 (1127–1182) |
| `sorted` | tantivy | 0.095 (0.093–0.096) | 0.308 (0.279–0.369) | 9289 (9229–9514) |
| `facet` | persia | 1.053 (1.046–1.063) | 2.269 (2.241–2.293) | 944 (930–948) |
| `facet` | tantivy | 0.141 (0.136–0.142) | 0.407 (0.396–0.429) | 6395 (6228–6592) |
| `typo/exact` | persia | 0.061 (0.059–0.062) | 0.535 (0.486–0.545) | 13233 (13191–13396) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.655 (1.611–1.657) | 7.871 (7.607–8.311) | 364 (362–373) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.014) | 0.068 (0.065–0.090) | 68065 (63866–69385) |
| `typo/relaxed` | persia | 0.620 (0.616–0.627) | 1.651 (1.592–1.752) | 1467 (1436–1480) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.147 (0.139–0.148) | 0.583 (0.543–0.610) | 5593 (5528–5857) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.379 (2.329–2.405) | 9.751 (9.575–9.815) | 299 (297–306) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.038 (0.037–0.041) | 0.135 (0.132–0.149) | 21373 (19884–21810) |
| `overconstrained/relaxed` | persia | 0.754 (0.747–0.761) | 1.398 (1.311–1.466) | 1452 (1442–1466) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Cold rows: first pass after the cold open

Run `2026-12-02-200k-560ff741fe2c`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Cache drop: see `open_cold.cache_drop` in the raw record.

| Row | Engine | p50 ms | p99 ms | queries/s |
|---|---|---|---|---|
| `term` | persia | 0.542 (0.523–0.550) | 1.289 (1.229–1.489) | 1742 (1651–1804) |
| `term` | tantivy | 0.665 (0.625–0.799) | 7.371 (7.091–7.431) | 756 (748–770) |
| `and` | persia | 0.436 (0.403–0.452) | 0.906 (0.848–1.051) | 2152 (2101–2280) |
| `and` | tantivy | 0.098 (0.094–0.102) | 0.696 (0.591–0.793) | 7278 (6778–8011) |
| `or` | persia | unsupported: no disjunction in the request API: user text is AND (SPEC §7.1.1), the query AST is internal | | |
| `or` | tantivy | 0.187 (0.180–0.189) | 0.546 (0.440–0.659) | 4673 (4513–4820) |
| `phrase` | persia | 0.530 (0.518–0.540) | 1.784 (1.664–2.151) | 1685 (1671–1732) |
| `phrase` | tantivy | 0.122 (0.121–0.125) | 1.914 (1.864–2.179) | 3248 (3170–3304) |
| `filtered` | persia | 0.633 (0.614–0.644) | 1.049 (1.004–1.185) | 1552 (1531–1605) |
| `filtered` | tantivy | 0.123 (0.120–0.132) | 0.428 (0.416–0.500) | 6636 (6332–6827) |
| `sorted` | persia | 0.887 (0.820–0.901) | 1.357 (1.175–1.706) | 1158 (1138–1245) |
| `sorted` | tantivy | 0.096 (0.093–0.097) | 0.374 (0.356–0.391) | 8852 (8640–9077) |
| `facet` | persia | 1.063 (1.024–1.083) | 2.109 (2.057–2.329) | 932 (918–969) |
| `facet` | tantivy | 0.140 (0.135–0.148) | 0.398 (0.370–0.453) | 6472 (6009–6628) |
| `typo/exact` | persia | 0.071 (0.070–0.073) | 0.471 (0.453–0.556) | 11856 (10833–12152) |
| `typo/exact` | tantivy | no value | | |
| `typo/fuzzy` | persia | no value | | |
| `typo/fuzzy` | tantivy | 1.666 (1.640–1.690) | 7.771 (7.663–7.879) | 361 (358–369) |
| `typo/plain` | persia | no value | | |
| `typo/plain` | tantivy | 0.013 (0.013–0.014) | 0.067 (0.061–0.071) | 69431 (61427–69708) |
| `typo/relaxed` | persia | 0.617 (0.614–0.631) | 1.543 (1.488–1.849) | 1465 (1449–1473) |
| `typo/relaxed` | tantivy | no value | | |
| `overconstrained/exact` | persia | 0.170 (0.162–0.172) | 0.653 (0.558–0.782) | 5000 (4860–5297) |
| `overconstrained/exact` | tantivy | no value | | |
| `overconstrained/fuzzy` | persia | no value | | |
| `overconstrained/fuzzy` | tantivy | 2.391 (2.333–2.413) | 9.727 (9.655–9.815) | 300 (297–306) |
| `overconstrained/plain` | persia | no value | | |
| `overconstrained/plain` | tantivy | 0.038 (0.038–0.040) | 0.140 (0.135–0.149) | 21155 (20161–21618) |
| `overconstrained/relaxed` | persia | 0.759 (0.733–0.771) | 1.436 (1.226–1.803) | 1435 (1407–1442) |
| `overconstrained/relaxed` | tantivy | no value | | |

## Indexing, size, open, memory

Run `2026-12-02-200k-560ff741fe2c`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable.

| Metric | persia | tantivy |
|---|---|---|
| indexing docs/s (durable commit per batch) | 16559 (3770–17024) | 55809 (53902–59783) |
| commit p99 ms | 346.88 (339.71–1500.16) | 267.26 (230.40–299.52) |
| index bytes | 81739400 (81739400–92864992) | 75482475 (75476158–75494539) |
| cold open ms | 207.70 (196.66–219.41) | 13.07 (12.69–13.24) |
| first query after cold open ms | 0.84 (0.81–0.95) | 19.70 (19.50–20.36) |
| peak RSS during load kB | 358148 (334896–369092) | 312140 (272056–329400) |
| peak RSS during queries kB | 154868 (133716–170704) | 329648 (295000–340024) |

## Relevance (MS MARCO dev small qrels)

Run `2026-12-02-200k-560ff741fe2c`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Tiers hold every judged passage, so values are above full-collection ones.

| Engine / variant / metric | value |
|---|---|
| persia default.mrr10 | 0.5135 (0.5133–0.5135) |
| persia default.ndcg10 | 0.5281 (0.5279–0.5281) |
| persia default.recall10 | 0.5921 (0.5921–0.5921) |
| persia fill10.mrr10 | 0.5473 (0.5471–0.5473) |
| persia fill10.ndcg10 | 0.5843 (0.5842–0.5843) |
| persia fill10.recall10 | 0.7137 (0.7137–0.7137) |
| tantivy and.mrr10 | 0.1405 (0.1405–0.1405) |
| tantivy and.ndcg10 | 0.1401 (0.1401–0.1401) |
| tantivy and.recall10 | 0.1468 (0.1468–0.1468) |
| tantivy or.mrr10 | 0.6097 (0.6094–0.6098) |
| tantivy or.ndcg10 | 0.6521 (0.6519–0.6522) |
| tantivy or.recall10 | 0.7971 (0.7970–0.7971) |

## Typo and over-constrained rows

Run `2026-12-02-200k-560ff741fe2c`, tier `200k`, 5 measured repetitions (median, range in parentheses), internal, single desktop, not publishable. Precision: the source document in the top 10.

| Row / variant | Engine | precision@10 | zero-result rate | levels (last repetition) |
|---|---|---|---|---|
| `overconstrained/exact` | persia | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {} |
| `overconstrained/relaxed` | persia | 0.497 (0.497–0.497) | 0.000 (0.000–0.000) | {"drop_terms": 131, "exact": 34} |
| `typo/exact` | persia | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {} |
| `typo/relaxed` | persia | 0.105 (0.105–0.105) | 0.000 (0.000–0.000) | {"drop_terms": 194, "exact": 6} |
| `overconstrained/fuzzy` | tantivy | 0.006 (0.006–0.012) | 0.533 (0.533–0.533) | {"fuzzy": 165} |
| `overconstrained/plain` | tantivy | 0.000 (0.000–0.000) | 0.794 (0.794–0.794) | {"plain": 165} |
| `typo/fuzzy` | tantivy | 0.350 (0.345–0.385) | 0.115 (0.115–0.115) | {"fuzzy": 200} |
| `typo/plain` | tantivy | 0.010 (0.010–0.010) | 0.970 (0.970–0.970) | {"plain": 200} |

## Correctness pass

| Engine | passed | docs | planted found | bodies round-tripped |
|---|---|---|---|---|
| persia | true | 200000/200000 | 64/64 | 100/100 |
| tantivy | true | 200000/200000 | 64/64 | 100/100 |

## Discarded repetition sets

- repetition 0: persia: other processes used 0.74 cores on average (limit 0.5)
- repetition 0: tantivy: CPU sensor at 90.2 °C (limit 90)
- repetition 3: tantivy: other processes used 0.53 cores on average (limit 0.5)
- repetition 3: tantivy: other processes used 0.52 cores on average (limit 0.5)
- repetition 3: persia: CPU sensor at 91.0 °C (limit 90)
- repetition 4: tantivy: other processes used 0.50 cores on average (limit 0.5)
- repetition 4: tantivy: other processes used 0.57 cores on average (limit 0.5)
- repetition 4: tantivy: CPU sensor at 90.2 °C (limit 90)
- repetition 5: tantivy: other processes used 0.51 cores on average (limit 0.5)
- repetition 5: tantivy: other processes used 0.52 cores on average (limit 0.5)

## Pins and environment

- corpus `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/corpus.jsonl` sha256 `81f689385e7ee56c7f3becf513dad5b3b87736c31d535b1101e6c0a34511e3ef` (200000 documents)
- queries `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/queries-1.jsonl` sha256 `f2dea26d7accf3116fa13287d3f1d8025ce2bfd41c08bc2467ce21e20f86b2b4` (seed Some(1))
- relevance `/home/tomasito/dev/persia-wt/perf-batch1/benches/compare/data/msmarco/200k/relevance.jsonl` sha256 `034cac43247a0bca36c767a5aa736cf9632cb4f2ed97569dd8e206813359e1d0`
- eligible: true []

```json
{
  "label": "internal, single desktop, not publishable",
  "cpu_model": "AMD Ryzen 5 3600 6-Core Processor",
  "cpu_topology": "1 socket(s) x 6 core(s) x 2 thread(s) = 12 logical",
  "cores": 6,
  "threads": 12,
  "cpu_mhz": "min 2200.0000 max 4208.2031",
  "governor": [
    "performance"
  ],
  "turbo": "cpufreq/boost=1",
  "smt": "on",
  "ram_kb": 32805692,
  "disk": "/dev/sda2 ext4   rw,relatime | device /dev/sda: CT480BX500SSD1    0 sata (ROTA 1 = rotational)",
  "os": "Ubuntu 24.04.5 LTS",
  "kernel": "7.0.0-31-generic",
  "virtualization": "none",
  "rustc": "rustc 1.99.0 (b940084d7 2026-09-28)",
  "git_sha": "560ff741fe2cb215a599f095fa7dc273c3cb1cb1",
  "load": [
    3.41,
    2.43,
    1.53
  ],
  "temps_c": [
    [
      "k10temp/Tccd1",
      72.75
    ],
    [
      "k10temp/Tctl",
      80.875
    ]
  ],
  "uptime": "01:39:04 up 81 days, 13:52,  1 user,  load average: 3.41, 2.43, 1.53",
  "clock": "std::time::Instant (CLOCK_MONOTONIC), harness side"
}
```

## Knobs

### persia — git 560ff741fe2cb215a599f095fa7dc273c3cb1cb1 (path dependency, this checkout)

| Knob | Value | Note |
|---|---|---|
| OpenOptions::durability | Fsync | acknowledged write survives power loss (SPEC §8.2.1) |
| write path | put_batch(batch) then Db::commit() per batch | put_batch syncs the WAL once per batch; commit flushes the memtable to a segment and syncs, the analogue of Tantivy's commit per batch |
| body.analyzer | en@1 | the shared analyzer (SPEC §6.3.3) |
| body.positions | true | phrase rows (BENCHMARKS.md §3.1) |
| body.k1 / body.b | 1.2 / 0.75 | SPEC §6.2 defaults, set explicitly |
| body.boost | 1.0 | default |
| category | keyword, facet: true | filter and facet rows |
| year / popularity | i64 | range filter / sort |
| relax (exact rows) | false | typo tolerance off on exact rows (BENCHMARKS.md §7.4) |
| relax (relaxed variant) | collection defaults | enabled, min_results 1, levels default, fallback static_rank (recency without a static rank), budget_ms 50, expansion cap 50 (SPEC §7.6) |
| relax (relevance fill10) | {min_results: 10, fill: true} | DECISION.md rule 3 |
| proximity | false | default (ADR-0036) |
| projection | none | id only, as on every engine |
| memtable / merges / block cache | defaults | SPEC §8.2, §8.5, §10.6 |

### tantivy — tantivy 0.27.0 (crates.io, exact pin)

| Knob | Value | Note |
|---|---|---|
| IndexWriter::commit | after every batch | fsyncs segment files and meta.json before it returns |
| Index::writer heap | 268435456 bytes | split over min(cores, 8) indexing threads |
| merge policy | LogMergePolicy (default) | during the load |
| segment parity | wait_merging_threads, then merge to the persia segment count (EngineOptions::target_segments) | NoMergePolicy afterwards; BENCHMARKS.md §3.1 |
| body tokenizer | SimpleTokenizer, RemoveLongFilter(256), LowerCaser, StopWordFilter(persia en list), Stemmer(English), AsciiFoldingFilter | closest chain to persia en@1; SimpleTokenizer splits on non-alphanumerics, not UAX#29 |
| body index option | WithFreqsAndPositions, stored | phrase rows; stored for the round-trip check |
| BM25 | k1 1.2, b 0.75 | Tantivy's fixed constants; BM25, not BM25F |
| category | STRING | FAST | filter (const score 0) and terms aggregation for facets |
| year / popularity | i64 INDEXED|FAST / FAST | range filter / sort by fast field |
| typo (fuzzy variant) | FuzzyTermQuery per term, distance 1 (4–7 chars) / 2 (≥ 8), transposition 1 | persia L4's distances |
| typo (plain variant) | no tolerance | exact terms |
| relevance or / and | BooleanQuery Should / Must of TermQuery | or = the query parser's default |
| reader reload | Manual, after prepare | every query sees the whole committed corpus |

