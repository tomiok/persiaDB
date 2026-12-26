# Stability: what a version number promises

Persia DB has three surfaces that a version number speaks for: the Rust API of the `persia` crate, the server's
HTTP API, and the on-disk format. The first two follow [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html)
through the release version, which every crate of the workspace shares. The on-disk format has a version number of its
own, which a release names but does not share ([SPEC §15](../SPEC.md#15-versioning-and-compatibility)).

A release version is `MAJOR.MINOR.PATCH`. Its **release line** is `MAJOR.MINOR`, written `MAJOR.MINOR.x` (for
example `0.1.x`, `1.2.x`). What each part may change is below, surface by surface. How a release is made is
[`docs/releasing.md`](./releasing.md).

**Before 1.0.** The first release is `v0.1.0-alpha`, and no release before 1.0 promises compatibility the way 1.0 will.
Cargo reads `0.MINOR.PATCH` with the minor in the place of the major: `0.3` to `0.4` may break anything, `0.3.1` to
`0.3.2` may not break the Rust API. Persia keeps that rule for the Rust API and the HTTP API. The format makes no
promise across releases until 1.0 (SPEC §15): a `0.x` release may refuse a file an earlier `0.x` release wrote.
A version with a suffix, such as `0.1.0-alpha`, is a pre-release on its line (`0.1.x`). SemVer calls it unstable: it
may not keep what its normal version (`0.1.0`) will promise, and Cargo selects it only when a requirement names it,
as `persia = "=0.1.0-alpha"` does.

## The Rust API

**What is covered.** The public API of the `persia` crate, as `crates/persia/public-api.txt` records it with the
default features and `async` (ROADMAP 10.1.12; CI fails a change of the surface that does not regenerate the file).
That includes the engine types `persia` re-exports (`Document`, `CollectionSchema`, the filter, sort, facet and
relaxation types), which the file lists in full.

**What is not covered.**

- Items marked `#[doc(hidden)]`, the `internal` and `test-hooks` features, and the `persia::internal` module
  (ADR-0051, ADR-0063): they exist for `persia-cli`, the fuzz targets and the tests.
- The other published library crates: `persia-engine`, `persia-format`, `persia-storage`, `persia-analysis` and
  `persia-blob` are published because `persia` depends on them, each at the same version, pinned exactly. Their own
  APIs may change in any release: depend on `persia`. `persia-proto` and `persia-server` have that version too and
  stay off crates.io until the server serves documents and search (ROADMAP 13.0.5, 13.0.6).
- The text of `Display`, `Debug` and log output, and the order of fields in them.
- Performance, and the relevance of results beyond what SPEC states (a ranking change is a release-note item, not a
  breaking change).

| Release | May change |
|---|---|
| Major (`1.x` to `2.0`) | Anything: remove or rename an item, change a signature, a default or the meaning of a call. |
| Minor (`1.2` to `1.3`) | Add items (a function, a method, a type, an enum variant or a field of a `#[non_exhaustive]` type, a cargo feature); deprecate an item (see [Deprecation](#deprecation)); raise the MSRV (see [Supported Rust versions](#supported-rust-versions)); move a public dependency to a new compatible version. |
| Patch (`1.2.3` to `1.2.4`) | Fix bugs without changing the surface. A fix may change behavior that contradicted SPEC or the docs. |

A semver-incompatible bump of a dependency whose types appear in the surface (`serde_json::Value` through
`Document::extra`, for example) is a major release.

Before 1.0, a `0.x` minor release may do what a major does, and a patch release what a patch does.

**How a change is checked.** The snapshot shows most changes of the surface (what it does not render is below); it
does not say whether one breaks a caller. CI's `semver` job (`just semver`, ROADMAP 10.5.12) runs
[cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks) on `persia`, with the default features and
`async`, against a release of it on crates.io, and fails a change that breaks the API without the bump the table
requires. Between two releases the workspace's version stays the last release's, and the bump the next release needs
is what the `[Unreleased]` section of [`CHANGELOG.md`](../CHANGELOG.md) declares: a pull request that breaks the API
adds an entry `` - **Breaking** (`persia`): ... `` there (its list of crates names `persia`), and the job then lets the
break pass; without one, an added item passes and a break the tool has a lint for fails. The release PR reads that
section to pick the version ([`docs/releasing.md`](./releasing.md), step 1), and the job checks the version it
picks: a release after a break must raise the minor before 1.0 (`0.2.0`) and the major after; from a pre-release such
as `0.1.0-alpha`, which promises nothing, its normal version `0.1.0` may break it too. Gaps remain, which review
covers:

- From a pre-release, the tool reads the normal version and a later pre-release of it (`0.1.0`, `0.1.0-alpha.2`
  after `0.1.0-alpha`) as a major release, since a pre-release promises nothing: that release PR is checked by
  nothing but the maintainer's reading of the changelog. Cargo's default requirement `persia = "0.1.0-alpha"` also
  accepts `0.1.0` and a later pre-release such as `0.1.0-alpha.2`: pin a pre-release with `=`.
- Once `[Unreleased]` declares a break of `persia`, the job checks nothing until the release (it will be a major one
  anyway): each later break needs its own entry, which review checks. The release PR is checked only when its
  `[Unreleased]` is empty, and a break declared after its merge is checked as one of the next release: nothing but
  the date fix of step 5 merges between the release PR and its tag ([`docs/releasing.md`](./releasing.md)).
- The tool does not follow `persia`'s re-exports into the crates they come from (`Document`, `CollectionSchema`,
  the query and relaxation types, `BlobRef`). For those, the job also compares the snapshot with the one in the
  release's package on crates.io (ROADMAP 10.5.29), while the workspace's version is a release there (a release PR,
  whose version is not yet, is left to the tool): a line of the release's snapshot that is gone or changed (a
  removed or changed item, field, variant, method, signature or trait impl, a dropped re-export), and a variant (or
  a variant's field) added where the release's snapshot shows no `#[non_exhaustive]`, fail under the same rule as
  the tool's findings. So does a field added to a struct the release's snapshot shows as buildable by a caller's
  struct literal (ROADMAP 10.5.33): one without `#[non_exhaustive]` and without the mark `{ /* private fields */ }`,
  which the snapshot writes after a struct with a private field (a unit struct counts as buildable; a tuple struct
  shows a private field as `_`, and a field added to it changes its line). The snapshot does not show everything:
  changes it does not render pass (the associated types of a trait impl, the variants of the engine's error types,
  which it names only in signatures, and a unit struct turned into an empty braced struct `{}` or back, since both
  render as `pub struct ...`). It also fails some changes that break nothing (a renamed parameter, a function made
  `const`, a new rendering of the same signature after a change of the renderer or of the nightly). Those pass
  without the declaration through [`scripts/semver-accepted.txt`](../scripts/semver-accepted.txt) (ROADMAP 10.5.32):
  the pull request that makes such a change adds an entry for each line it changes, the release's line (`- ...`)
  and the line that replaces it (`+ ...`), and says why it breaks nothing; review checks that claim, which the job
  takes on trust. An entry the change does not need (its release line is not gone, or its replacement is not
  added) fails the job, declared or not. An entry accepts a gone line, never an added variant or field. One that
  replaces the line of a struct with its marked line does say that the release's struct had a private field
  (0.1.0-alpha's snapshot predates the mark), so a field added to that struct then passes: review checks that such
  an entry only renders the struct anew. No entry makes a struct buildable. The release PR empties the list
  ([`docs/releasing.md`](./releasing.md), step 5), and the job fails it while the list has an entry.
- It passes an added item in a patch release, which the table does not allow.

## The server's HTTP API

**What is covered.** The HTTP/JSON API of `persia-server` (SPEC §12): its paths and methods, the request and
response fields, the status codes, and the error codes. The gRPC API it mirrors (`persia.proto`, SPEC §12.2)
follows the same rules: its calls and messages, the gRPC code of each embedded error code (the table of SPEC §12.2,
"Errors"), the names under the metadata key `persia-error-code`, and the three metadata keys themselves,
`persia-error-code`, `x-request-id` and `persia-put-count`. So does the SPEC JSON both carry (schemas, documents,
search requests and responses, in gRPC's `string` fields): its sections of the SPEC define it. The server ships with
the release version of the workspace, so the server's version is the API's. `persia-server` is in development
(ROADMAP 13.0): on `main` it serves part of the gRPC API (`Commit`, `Stats`, the collection admin calls, the
document calls `Put`, `Delete` and `Get`, and `Search`) and answers `UNIMPLEMENTED` to the rest (the blob calls);
this HTTP API is not written (ROADMAP 11.3.1, in M11), and the binary in the archives of `v0.1.0-alpha` is a
placeholder that answers only `--version`. This section is the rule the server will follow.

**What is not covered.** The text of error messages, log lines and metrics names (metrics follow the release
notes), and the order of fields in a JSON object the SPEC does not fix (§6.4.1 and §7.5.2 fix theirs).

| Release | May change |
|---|---|
| Major | Remove or rename a path, a field or a code; make an optional request field required; change a default or the meaning of a field. |
| Minor | Add a path, an optional request field, a response field, or a value of a field documented as open; deprecate any of them. A client must ignore response fields it does not know. |
| Patch | Fix bugs without changing the API. |

Before 1.0, a `0.x` minor release may do what a major does.

## The on-disk format

**What is covered.** The bytes of a database file and of its blob pack, as SPEC §4, §5, §8 and §9 define them. The
format has a version of its own, `format_major.format_minor` with feature flags, recorded in each file and in each
segment, and its rules are [SPEC §15](../SPEC.md#15-versioning-and-compatibility): a `format_major` bump is breaking
and older readers refuse it; a `format_minor` bump is additive; a feature an older reader cannot handle is an
`incompat_flags` or `rocompat_flags` bit.

How a release may move the format:

| Release | May change |
|---|---|
| Major | Write a new `format_major`. A release still reads every format version released since 1.0. |
| Minor | Set a new `incompat_flags` or `rocompat_flags` bit or a new encoding version, so an older release may refuse a file it wrote, or read it without rewriting it. Read every format version an earlier release of the same major wrote. |
| Patch | Nothing in the format: a patch release reads and writes what the release line did. |

Writing to a file with a newer release can make it unreadable by an older one: new segments are written in the newer
format, and a database may mix segment versions while compaction upgrades the old ones (SPEC §15). Golden files for
every released format version are kept forever, and CI opens them (SPEC §15).

A version of a built-in analyzer is not a format version, and acts like one in one direction. A release that moves
the analyzers to another Unicode version gives a new version to each one whose output changes (SPEC §6.3.1) and
writes it into the collections it creates; an older release refuses, as unsupported, a database with a collection
at a version it lacks (SPEC §6.2.2). The release after `0.1.0-alpha` does that for Unicode 18.0.0: `de`, `en`, `es`,
`fr`, `it`, `pt` and `standard` are at version 2 (SPEC §6.3.3). It opens what `0.1.0-alpha` wrote and leaves those
collections at version 1, which it analyzes on the 18.0.0 tables: in the contexts the fingerprint test probes (SPEC
§6.3.1), only text with characters first assigned in Unicode 18.0 analyzes differently than when it was indexed.
`0.1.0-alpha` cannot open a database with a text field at version 2 of one of the seven, which the newer release
gives a new collection, or a field added to one, that names the analyzer without a version.

Before 1.0, a release may refuse any file an earlier release wrote, but it does not misread one: a format version is
frozen once a release writes it, a release before 1.0 included, so a later change to the layout sets an
`incompat_flags` or `rocompat_flags` bit, or bumps `format_major` or the changed encoding's version, and a release that
does not know the change refuses the file or, for a `rocompat_flags` bit, reads it without rewriting it (SPEC §15,
ROADMAP 10.5.28).
`v0.1.0-alpha`, the first release, says at the top of its release notes (the section `[0.1.0-alpha]` of
`CHANGELOG.md`, ROADMAP 10.5.2) that it writes format 1.0, that a later `0.x` release may refuse a file it wrote, and
that a database may then have to be built again from the data it was indexed from.

The format's version is independent of the release version: a release may keep the format, and a format change
comes with the release that writes it. The release notes name the format version a release writes under **Format**
(`CHANGELOG.md`).

## Deprecation

An item is deprecated before it is removed, so a caller sees a warning for at least one release before a build or
a request breaks.

**How each surface deprecates.**

- **A public item of the Rust API** carries `#[deprecated(since = "X.Y.Z", note = "...")]`: `since` is the first
  release that ships the deprecation, and the note names the replacement (or says there is none, and why). Its doc
  comment says the same. A repository check (`cargo test -p xtask`) refuses a `#[deprecated]` in a published crate
  without `since` or without a note.
- **A request field of the HTTP API** (or of the request JSON, SPEC §7.1.4) is still accepted with its meaning, and
  the server logs a warning that names the field and its replacement each time a request uses it. The API reference
  marks it deprecated.
- **A CLI flag or command** still works, prints a warning naming the replacement to standard error (never to standard
  output, which scripts read), and `--help` marks it deprecated.
- Each deprecation has an entry under **Deprecated** in `CHANGELOG.md`, in the release that ships it.

**How long it stays.** A deprecation ships in a minor release (or a major one), never a patch. A deprecated item, field
or flag stays through at least **one minor release** that ships it deprecated, and only a major release removes it,
with an entry under **Removed**. An item deprecated in `1.4.0` can go in `2.0.0`; an item deprecated in `2.0.0`
itself stays through at least one `2.x` minor release and goes in `3.0.0` at the earliest.

**Before 1.0**, an item may be removed in the next `0.x` minor release without a deprecation first. Where the
replacement exists already, Persia deprecates in one `0.x` release and removes in a later one.

**The on-disk format** does not deprecate: SPEC §15 governs it instead. A release may stop writing a format version
or a feature flag, and it keeps reading it as [The on-disk format](#the-on-disk-format) states.

**A worked example.** Suppose (hypothetically) that `SearchRequest::top(n)` is renamed `limit(n)` in `1.4.0`:

1. `1.4.0` adds `limit` and marks the old method, so a caller's build warns:

   ```rust,ignore
   #[deprecated(since = "1.4.0", note = "use `SearchRequest::limit`, which it calls")]
   pub fn top(self, n: usize) -> Self {
       self.limit(n)
   }
   ```

   The request JSON's `top` key is still read as `limit` and logs a warning, and `persia search --top` prints one to
   standard error. `CHANGELOG.md` lists `limit` under **Added** and `top`, the key and the flag under **Deprecated**.
2. `1.5.0` and every later `1.x` release keep all three working, with the warnings.
3. `2.0.0` removes them, listed under **Removed**. A caller who fixed the warnings in `1.x` has nothing to change.

## Supported Rust versions

The MSRV is **Rust 1.100.0**. It is `rust-version` in the workspace's `Cargo.toml`, and a repository check fails when
the two differ (ADR-0075).

- A release builds with every stable Rust from its MSRV on. Its MSRV is never newer than the second-newest stable
  Rust release on the day it is published: the latest stable and the one before it are always supported.
- Raising the MSRV is a minor release, never a patch (before 1.0, a `0.x` minor), with an entry under **Changed** in
  `CHANGELOG.md`. Cargo's MSRV-aware resolver (resolver 3) can then pick, for a user on an older Rust, the last
  release that builds. After a pre-release, its normal version or a later pre-release of it may raise the MSRV,
  move the exact pin and the bound, and add analyzer versions (ADR-0075, amended 2026-12-20): the release after
  `0.1.0-alpha` does all three.
- CI's `msrv` job checks every target and every feature of the workspace with the MSRV toolchain, and runs the test
  suite with it whenever the MSRV differs from the toolchain the repository pins for development
  (`rust-toolchain.toml`, which may be newer, never older).
- Building is not the whole promise for text analysis. The analyzers read std's Unicode tables (case mappings and
  `char` properties), and SPEC §6.3.1 defines analysis by Unicode 18.0.0, which the std of Rust 1.100.0 (the MSRV)
  and of 1.100.1 carries: on those a build reports nothing. A later Rust may carry another Unicode version. Such a
  build compiles and says so (ADR-0025 decision 4): the engine logs one `tracing` warning per process the first
  time a database is created or opened, the `persia` command prints it to standard error, and
  `persia_analysis::UNICODE_TABLES` states the version of each set of tables (reading it needs `persia-analysis`
  as a direct dependency, at `persia`'s version). Text can then analyze differently from a build on 18.0.0
  wherever the two versions differ, so index and query with the same build; analyzer output is the one SPEC §6.3.1
  states only on a Rust whose std is on Unicode 18.0.0.
- Two dependencies are pinned exactly: `fst` (`=0.4.7`, whose parser the engine re-checks) and
  `unicode-normalization` (`=0.1.26`, the analyzers' Unicode 18.0.0, SPEC §6.3.1). A third is bounded:
  `unicode-segmentation` (`~1.14.0`, the 1.14 releases, on Unicode 18.0.0). A project that needs another `0.4.x` of
  `fst`, another `0.1.x` of `unicode-normalization`, or a `unicode-segmentation` below 1.14 or from 1.15 on in the
  same build cannot use that release of `persia` (a semver-incompatible version of any of them can sit beside it);
  moving a pin or the bound is a minor release, or the release after a pre-release (above). A build that replaces
  either Unicode crate with one at another Unicode version (a `[patch]`) does not compile: `persia-analysis`
  checks the version each states (ADR-0025).

## Supported versions

A **release line** is `MAJOR.MINOR.x`: every patch release of one minor release. Fixes land on `main` first and are
released as patches of the lines below.

- **Before 1.0**, only the newest `0.x` line receives fixes, bug fixes and security fixes alike. A new `0.x` minor
  release ends the support of the line before it on the day it ships: upgrade to the new line.
- **From 1.0**, the newest minor line of the newest major receives bug fixes and security fixes. The minor line
  before it receives security fixes for **3 months** after its successor ships. When a new major ships, the last minor
  line of the previous major receives security fixes for **6 months**.

The table names each line that receives fixes today. The release checklist ([`docs/releasing.md`](./releasing.md))
updates it at every release, and a repository check fails when the line of the workspace's version is missing from
it, or when this table and the one in [`SECURITY.md`](../SECURITY.md) differ.

| Release line | Bug fixes | Security fixes | Until |
|---|---|---|---|
| `main` | ✅ | ✅ | always: every fix lands here first |
| `0.1.x` | ✅ | ✅ | the day the next `0.x` minor release (`0.2.0`) ships |
