# ADR-0025: Unicode version bumps of built-in analyzers

- Status: proposed
- Date: 2026-10-26
- Related: SPEC §6.3, §6.3.1, §6.3.3, §6.2.4; ROADMAP 4.1 (review), 4.4.6, 10.5.13, 10.5.19; ADR-0075

## Context

Every built-in analyzer depends on Unicode data: UAX #29 word boundaries (`unicode-segmentation`), NFKC and canonical
decompositions (`unicode-normalization`), and `char` properties and case mappings (the standard library). SPEC §6.3.1
pins one Unicode version for all of them (`persia_analysis::UNICODE_VERSION`, 17.0.0), and a test fails when a
dependency or toolchain update moves any of them. SPEC §6.3 also says a released analyzer version never changes its
output, and §6.3.1 that moving the Unicode version changes the version of every analyzer whose output it changes. Two
things were missing: a way to know *which* analyzers a bump changes, and what becomes of the old versions, since a
build carries one set of Unicode tables and cannot reproduce the output of the previous ones.

## Decision

1. **Fingerprints.** Every current built-in analyzer version has a recorded fingerprint: FNV-1a 64 over its tokens
   (text, span, position) for every Unicode scalar value in a set of probe contexts, one probe per line so probes
   never join (`tests/unicode_fingerprints.rs`). The contexts are chosen to tell the UAX #29 word-break classes apart:
   alone, between letters and digits, after `a.` and `1.` (`MidLetter` vs `MidNum`: `a.x` is one word, `a.5` two),
   before a quote (`Hebrew_Letter`), doubled and around a period (self-joining classes such as `Katakana`), and next
   to an accent (case, folding, composition). A change that moves a fingerprint fails the test, which lists the
   analyzers it moved with their new fingerprints; a change visible only outside these contexts can go unnoticed, so
   the contexts grow when a review finds such a case. The test takes seconds in release and runs on every pull
   request (`ci.yml`) and nightly, so a `Cargo.lock` or toolchain change that moves a fingerprint fails its own PR.
2. **New versions for changed analyzers only.** The trigger is any moved fingerprint, not only a change of
   `UNICODE_VERSION`: a `unicode-segmentation` or `unicode-normalization` patch release can fix a table or the
   algorithm within one Unicode version. Each listed analyzer gets a new version with the same chain and records its
   new fingerprint; analyzers whose fingerprint is unchanged keep their version. Unversioned names in new definitions
   resolve to the new version (§6.2.2), and evolution keeps existing fields at theirs (§6.2.4).
3. **Superseded versions keep working.** A superseded version stays in `BUILTIN_ANALYZERS` and is built with the
   build's tables: a field indexed with it opens and is queried as before, and only text affected by the changed tables or
   algorithms (characters whose properties changed, or sequences an algorithm fix treats differently) can analyze
   differently from when it was indexed. Reindexing into a collection at the
   new version (§6.2.4) restores exact agreement. SPEC §6.3 now says what is frozen: a version's chain and tables,
   and, for the current version of each analyzer, its output under the build's Unicode version.
4. **A build checks its tables** (added 2026-12-12, ROADMAP 10.5.13). The comparison of the three table sources with
   `UNICODE_VERSION` ran in this repository's tests only, and a program that depends on `persia` chooses two of the
   sources itself: the Rust it compiles with, and the `unicode-segmentation` its lockfile resolves. On 2026-12-12
   both had moved: Rust 1.100.0 and later carry Unicode 18.0.0 in std (1.99.0, the pin and the MSRV, carries
   17.0.0), and `unicode-segmentation` 1.14.0 (2026-12-08) is on 18.0.0, which the requirement `^1.13.3` admitted,
   so a fresh build resolved it. Measured with the fingerprints of decision 1: std on 18.0.0 with the locked crates
   moves none of the nine built-in analyzers; `unicode-segmentation` 1.14.0 moves seven (`de`, `en`, `es`, `fr`,
   `it`, `pt`, `standard`), on either std. So:
   - **The two crates are held by the manifest, and a constant fails the build.** `unicode-segmentation` is required
     as `~1.13.3` (the 1.13 releases from 1.13.3 on; today that one, on 17.0.0), beside the exact `unicode-normalization = "=0.1.25"`
     (ADR-0075 decision 5), so a fresh build resolves the releases the fingerprints were recorded with. And
     `persia-analysis` compares the version each crate states with `UNICODE_VERSION` in a constant
     (`src/unicode.rs`): a build in which either differs (a `[patch]`, or a release that moves its tables within the
     admitted range) does not compile, with a message that names the crate and its requirement. There is no way to
     switch that off.
   - **The standard library is reported, not checked.** Its tables come with the compiler, which a release cannot
     pin, and failing the build would refuse every stable Rust from the one that moves std on (ADR-0075 decision
     2). `persia_analysis::UNICODE_TABLES` states the version of each of the three sources, and
     `persia_analysis::unicode_tables_warning()` is a sentence naming each source that is not at `UNICODE_VERSION`:
     `persia-engine` logs it once per process, as a `tracing` warning, the first time a database is created or
     opened, and the `persia` command prints it to standard error before it runs a command. In this repository the
     unit test still fails when std moves, on the pinned toolchain and on the MSRV.
   - **What the check cannot see.** It compares stated versions, not tables: a table fix within one Unicode version
     passes it, and stays the business of the fingerprints, which run here and not in a user's build. A `1.13.x`
     release of `unicode-segmentation` newer than the locked one reaches a user's fresh build before this
     repository's lockfile.
5. **The move to Unicode 18.0.0** (added 2026-12-20, ROADMAP 10.5.19, the maintainer's decisions). The release
   after `0.1.0-alpha` ships on 18.0.0. The versions decision 4 names are those of its date; this decision moves
   them:
   - **The three sources move together.** `UNICODE_VERSION` is `(18, 0, 0)`, `unicode-segmentation` is required as
     `~1.14.0` and `unicode-normalization` as `=0.1.26`, and the MSRV is Rust 1.100.0, the first whose std carries
     18.0.0 (ADR-0075, amended the same day). Measured with the fingerprints of decision 1: with
     `unicode-segmentation` on 18.0.0, `unicode-normalization` and std each change output too (four builds that
     differ only in those two sources give four fingerprints for `de`), so no release can mix them.
   - **Version 2 for the seven that move.** `de`, `en`, `es`, `fr`, `it`, `pt` and `standard` get version 2, with
     the chain of version 1; `keyword` and `whitespace` move in no build and stay at 1 (decision 2). Version 1 of
     the seven stays listed (decision 3). In the probe contexts the outputs differ on 12,860 code points, the same
     set for each of the seven, all first assigned in Unicode 18.0 (it assigns 13,007); no code point assigned
     earlier changes. 68 of them depend on the normalization tables and 20 on std's case mappings.
   - **What a database of `0.1.0-alpha` meets.** It opens with no message, its fields stay at version 1, and they
     are indexed and queried on the 18.0.0 tables: a query with a character new in 18.0 can miss text that
     `0.1.0-alpha` indexed around it, and the other way round, until the collection is rebuilt at version 2 (no
     command or API rebuilds one yet, ROADMAP 33.2.1; saying which fields are on a superseded version is ROADMAP
     10.5.51, amended below). In the other direction `0.1.0-alpha` refuses, as unsupported, a database with a text field at version
     2 of one of the seven, which a newer build gives a new collection, or a field added to one, that names the
     analyzer without a version: also a database it wrote itself once a newer build added such a field to it.
   - **The warning side of the report is a probe build.** The dated nightly's std is on 18.0.0 too and no Rust
     carries a later version, so no toolchain shows the warning of decision 4 any more. `just repo-checks` and CI
     run the three tests in a build with `--cfg persia_unicode_report_probe`, on the pinned toolchain and in its
     own target directory: under that cfg `unicode_tables_warning` reads the standard library as at 99.0.0.
     `UNICODE_TABLES` and analysis are untouched, so the switch can add a warning and never hide one, and being a
     cfg it is no feature a dependent or `--all-features` can turn on. What it gives up: the path from a std that
     really differs is no longer run end to end, and rests on the unit tests of the sentence and on
     `UNICODE_TABLES` reading `char::UNICODE_VERSION`.

## Consequences

- Most bumps change few analyzers or none: Unicode keeps normalization stable for assigned characters, and many
  releases only assign new characters, which change output only for text that uses them.
- The drift of a superseded version is bounded and detectable: the build knows which versions are superseded, so a
  later layer can warn about fields still on one or offer a reindex. Amended 2026-12-20 (ROADMAP 10.5.51): `persia
  stats` is that layer for now. It names each `text` field's analyzer and version and marks a version that a newer
  built-in supersedes, in its text report and in `--json` (SPEC §8.6). The open still says nothing, the embedded API
  has no method for it, and nothing offers a reindex (ROADMAP 33.2.1).
- The fingerprints also catch a chain or table change that skipped its version bump, in its own PR.
- The compatibility is one-way: a newer build runs a superseded `es@1` on its tables, but an older build refuses a
  collection at `es@2` (unsupported, §6.2.2) even when its chain is the same, since it cannot know that the only
  difference is Unicode data it lacks.
- A build on a Rust whose std is on another Unicode version analyzes with those case mappings and `char` properties
  (`LowercaseFilter`, the whitespace tokenizer, query-text splitting), and says so only through the warning: a host
  that installs no `tracing` subscriber and never reads `UNICODE_TABLES` sees nothing. Moving the analyzers to the
  Unicode version of the newest stable Rust (ROADMAP 10.5.19), or tables of their own for those properties
  (ROADMAP 10.5.20), would end that. Amended 2026-12-20: decision 5 made that move, so every stable Rust from the
  MSRV on agrees with `UNICODE_VERSION` until one moves std again.
- `cargo xtask unicode-tables` (CI's `repo-checks` job) builds a probe against a copy of each crate with its stated
  version rewritten, and requires the build to fail in `persia-analysis` with that crate's message. The report is
  tested on both sides: with the pinned toolchain the tests show that nothing is reported, and `just repo-checks`
  runs them again with the dated nightly, whose std is ahead, where they show the one warning. Those runs set
  `PERSIA_EXPECT_UNICODE_REPORT`, so they fail, rather than pass on the other side, once the nightly's std equals
  `UNICODE_VERSION` (ROADMAP 10.5.19 meets that). Amended 2026-12-20: it did, and the second run is now the probe
  build of decision 5, which sets the same variable.
- The compatibility of decision 5 is one-way in practice too: a program on `0.1.0-alpha` cannot read what the next
  release creates, and nothing in a newer build says that a collection is still at version 1. Amended 2026-12-20:
  `persia stats` now says it (ROADMAP 10.5.51, see above); the open and the embedded API still do not.

## Alternatives considered

- **Reject superseded versions** (report them as unsupported, ROADMAP 4.4.11): exact, but a library update would make
  every collection on a changed analyzer unqueryable until reindexed, which breaks the zero-friction pillar for a
  change that usually touches a handful of rarely used characters.
- **Ship old Unicode tables** for superseded versions: exact and compatible, but means vendoring and maintaining
  several copies of UAX #29, normalization and case tables, which the dependency policy avoids (CLAUDE.md).
- **Fingerprint only assigned characters**: would need a General_Category table the crates do not expose; probing
  every scalar value is cheap enough and also covers newly assigned characters.
- **Fail the build on std too** (decision 4), with a `--cfg` to opt out: the strict reading of "never silently", but
  the newest stable Rust would then fail by default from the day it moves std, and std on 18.0.0 was measured to
  move no built-in fingerprint. Rejected by the maintainer (2026-12-12) for the report.
- **Leave `unicode-segmentation` on a caret and let the constant stop the build** (decision 4): no requirement is
  tightened, but every new project's first build fails until its user runs `cargo update --precise`. Rejected by
  the maintainer (2026-12-12) for the bound. An exact `=1.13.3` would also stop a table-changing `1.13.x`, at the
  cost of refusing every other `1.13.x` in a downstream graph.
- **Stay on 17.0.0** (decision 5): the pinned toolchain could then never leave 1.99, and every build from source on
  Rust 1.100 or later would analyze with std's 18.0.0 tables and say so only through the warning.
- **Keep version 1 and let its output change** (decision 5), since a pre-release promises nothing: fewer tests to
  touch, but an older build would then open and write a newer build's database on its own tables with no refusal,
  and nothing would tell which collections predate the move.
- **Version 2 for all nine** (decision 5): uniform, but decision 2 gives a new version only to the analyzers whose
  fingerprint moves.
- **For the warning side** (decision 5): a dated nightly on the next Unicode version does not exist; running the
  three tests on Rust 1.99.0 with `--ignore-rust-version` shows the real path but makes a Rust below the MSRV a
  second, undeclared one for everything those tests build; a Cargo feature in place of the cfg follows the
  `test-hooks` precedent but can be turned on by any dependent and by `--all-features`.
