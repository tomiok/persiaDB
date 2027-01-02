# CLAUDE.md — Persia DB

Persia DB is an **embedded, single-file, cloud-native search database** written in Rust.
Think "SQLite for search": open a file, index documents, get ranked results that
(by default) never come back empty. The same on-disk format can be served from
object storage (S3 / GCS / Azure) and scaled horizontally on Kubernetes.

The authoritative design lives in [`SPEC.md`](./SPEC.md). Work is planned in
[`ROADMAP.md`](./ROADMAP.md); every leaf item there maps to one GitHub issue.
Current status is in [`PROGRESS.md`](./PROGRESS.md) (generated from ROADMAP checkboxes — **read it at the start of every task**).
**If code and SPEC disagree, stop and fix the SPEC first (or ask), never silently diverge.**

## Product pillars (do not trade these away)

1. **Zero friction**: `Db::open("app.persia")` just works. No daemon, no config files.
2. **Own engine**: the search engine (index format, analysis, scoring, query) is written
   from scratch in this repo. No Tantivy, Lucene bindings, SQLite, RocksDB, or any other
   search/storage engine as a dependency.
3. **Never zero results by default**: query relaxation is a core feature, not an add-on.
4. **Cloud-native**: immutable segments, object-storage friendly, stateless query nodes.
5. **Correctness over speed, then speed**: durability and crash safety are non-negotiable;
   performance claims must be backed by reproducible benchmarks.

## Repository layout

```
crates/
  persia-format/    # on-disk primitives: encodings, frames, superblock, checksums (no I/O policy)
  persia-storage/   # Storage trait + backends (memory, local file; the cloud backends are persia-cloud)
  persia-analysis/  # tokenizers, normalizers, stemmers, analyzers
  persia-engine/    # segments, indexing, WAL, compaction, query, scoring, relaxation
  persia-blob/      # content-addressed blob store (chunks, dedup, GC)
  persia-cloud/     # cloud backends (S3, GCS, Azure): a synchronous Storage over object_store on a private runtime (ADR-0078); publish = false
  persia/           # public embedded API (Db, Collection) — the facade users import
  persia-ffi/       # planned C ABI for embedded Go and TypeScript (ADR-0018). Not created yet.
  persia-proto/     # .proto definitions + generated code
  persia-server/    # gRPC + HTTP server binary (Docker image)
  persia-cli/       # `persia` CLI: inspect, dump, verify, compact, bench
  persia-testutil/  # dev-only: shared proptest strategies, synthetic generators, test helpers (never a normal dependency)
  persia-engine-tests/ # never published: the engine tests that need persia-testutil (relax suites), as a dev-dependency only
  persia-docs/      # never published: website guide doctests + docs/ tables checked against persia's public API
sdk/
  rust/             # persia-client, network client (SPEC §13.2). Not created yet.
  go/               # persia-go, network client (SPEC §13.2). Not created yet.
  persia/           # planned embedded Go binding, package persia, cgo (ADR-0018). Not created yet.
  node/             # planned TypeScript N-API package (ADR-0018). Outside the Cargo workspace. Not created yet.
tests/
  fixtures/         # none at the root: golden files live in the owning crate, crates/<owner>/tests/fixtures/<family>/v<version>/ (SPEC §15)
  integration/      # cross-crate + docker-compose based tests
  synthetic/        # data generators, load & chaos scenarios
benches/            # criterion + end-to-end benchmark harness
fuzz/               # cargo-fuzz targets
docs/adr/           # architecture decision records
xtask/              # repo tooling in Rust: `cargo xtask check-deps | progress | ...`
.claude/agents/     # subagents: test-writer, code-reviewer, integration-tester
.claude/skills/     # skills: implement-issue
PROGRESS.md         # GENERATED status graph — never edit by hand
```

## Commands

`just check` runs what CI runs on every PR except its slower `miri`, `msrv`, `publish-dry-run` and `package-tests` jobs (`just miri`, `just msrv`, `just publish-dry-run`, `just package-tests`), `test-windows`, the `install` and `binstall` jobs (they install the newest Release, and the Release of the workspace's version), the `brew` job (it installs from the Homebrew tap), and the `emulators` job (`just integration`, it needs Docker); it needs the network (`scripts/semver.sh` reads crates.io's index); `just` lists all recipes. The underlying commands:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace                       # unit + property tests (must be fast, < 2 min)
cargo test --workspace --features slow       # extended property tests (each crate has `slow = []`; gate with #[cfg(feature = "slow")])
cargo nextest run --workspace                # preferred runner if installed
cargo deny check                             # licenses + advisories
bash scripts/lint.sh                         # shellcheck on scripts/*.sh, actionlint on the workflows (pinned downloads; first in `just lint`)
bash scripts/semver.sh                       # cargo-semver-checks: persia's API vs its crates.io release (pinned download; `just semver`)
just fuzz <target> [seconds]                 # dated nightly from .github/nightly-toolchain
cargo bench -p persia-engine
just miri                                    # Miri on persia-format and the engine's pure parsers (dated nightly)
just server-release                          # persia-server's suite optimized, as the nightly runs it; before a PR that changes the server
just integration                             # docker-compose: MinIO, fake-gcs, azurite
just image                                   # build persia-server's image from the Dockerfile and test it (Docker; not in `just check`)
cargo xtask progress --record                # regenerate PROGRESS.md + append today's snapshot
cargo xtask progress --check                 # CI: fail if PROGRESS.md is stale
cargo xtask check-deps                       # crate dependency rules (direction, allowed list, no build.rs)
cargo xtask unicode-tables                   # persia-analysis refuses a build on other Unicode tables (probe builds)
cargo xtask fixtures [--check]               # regenerate golden fixtures / CI: fail if they are stale
just release-settings [--check]              # tag rulesets + immutable releases as GitHub's API answers (read-only); --check before a tag
```

Always run fmt, clippy and tests before declaring a task done.

## Toolchain

- Pinned in `rust-toolchain.toml`; rustup picks it up automatically.
- MSRV policy (ADR-0075): the MSRV is `rust-version` in `Cargo.toml`, stated in `docs/stability.md`; it may be older
  than the pin, never newer (tests in `xtask/src/repo_checks.rs` and `repo_checks/stability.rs` enforce both). It is
  never newer than the second-newest stable Rust when a release is published, and only a minor release raises it,
  never a patch. After a pre-release, its normal version or a later pre-release of it may raise the MSRV, move the
  exact pin and the bound, and add analyzer versions. CI's `msrv` job (`just msrv`) checks every target and feature with it, and runs the tests with it once it is not
  the pin. Bumping the pin does not move the MSRV; raising the MSRV is its own change, with a CHANGELOG entry.
- Bump cadence: within ~6 weeks of each stable release, as a standalone PR that also fixes any new clippy lints.
- Nightly-only tools (cargo-fuzz, Miri) use the **dated** nightly in `.github/nightly-toolchain` (CI and `just`
  read it from there), so they stay reproducible too. Bump it deliberately, like the stable pin.

## Coding rules

**Safety & errors**
- `#![forbid(unsafe_code)]` in every crate **except** `persia-format::mmap` (and any module
  explicitly listed in an ADR). Every `unsafe` block needs a `// SAFETY:` comment stating the invariant.
- Library crates never `panic!`, `unwrap()`, `expect()` or index out of bounds on data that
  comes from disk, network, or users. **Corrupted input must produce `Err(Error::Corrupt{..})`**, never UB or a panic.
- Errors: `thiserror` in libraries, `anyhow` only in binaries and tests.
- Integer arithmetic on sizes/offsets uses checked ops (`checked_add`, `try_from`).

**Format discipline**
- Anything written to disk is little-endian, explicitly sized (`u32`, `u64`), and covered by a checksum.
- Any change to on-disk layout requires: (1) SPEC.md update, (2) format version bump or feature flag,
  (3) an ADR in `docs/adr/`, (4) a golden-file test. No exceptions.
- Segments are **immutable** once written. Never mutate a published segment.
- Write order is part of correctness: data first, commit record last, then fsync/ack (see SPEC §8).

**Architecture**
- `persia-engine` is **synchronous** and storage-agnostic; it talks to I/O only through the `Storage` trait.
  The embedded stack (`persia`, `persia-engine`, `persia-blob`, `persia-storage`, `persia-format`, `persia-analysis`,
  `persia-cli`) is synchronous and has no async runtime: its threads are `std::thread`, joined on close (ADR-0064).
  `async` lives in `persia-server`, which uses the embedded crates only through their runtime-free API (the
  synchronous calls and `persia`'s `AsyncDb`, never `spawn_blocking` on a `Db`; ADR-0064 amended), and in
  `persia-cloud` (ADR-0078): the cloud backends, object_store on a private runtime driven and dropped only on a thread
  each store owns, behind the synchronous `Storage`. `persia-cloud` is not an embedded crate; how `persia` reaches it
  is decided at ROADMAP 12.3/12.5 (12.1.13).
- Dependencies point downward. No cycles, no upward edges (enforced by `cargo xtask check-deps`; `ALLOWED` in `xtask/src/check_deps.rs` is the source of truth):
  - `persia-format` ← `persia-storage` ← `persia-engine` ← `persia` ← `persia-server` ← network SDKs (`persia-proto` sits beside `persia-server`).
  - A future `persia-ffi` (ADR-0018) may depend only on `persia`. It is not in the workspace. Adding it updates `ALLOWED` in `xtask/src/check_deps.rs` and `UNSAFE_ALLOWED` in `xtask/src/repo_checks.rs` in the same change. The TypeScript package lives outside the workspace so its build script does not violate the no-`build.rs` rule.
  - `persia-analysis` has no internal dependencies; it is used by `persia-engine`.
  - `persia-blob` depends on `persia-format` + `persia-storage`; it is used by `persia` (not by the engine).
    Shared value types (`BlobRef`, `BlobId`) live in `persia-format` so the engine can store them.
  - `persia-cloud` depends on `persia-storage` only (its tests also on `persia-engine`); no crate depends on it yet (ADR-0078, ROADMAP 12.1.13).
  - `persia-testutil` is a `[dev-dependencies]` entry only.
  - `xtask` may depend on `persia-format` (it writes the golden fixtures; so every `cargo xtask` command also builds
    `persia-format` and its zstd C library the first time).
- Public APIs are small, documented (`#![deny(missing_docs)]` on public crates), and have doctests.

**Dependencies**
- Allowed building blocks (libraries): `fst`, `roaring`, `zstd`, `crc32c`, `xxhash-rust`, `memmap2`, `ciborium`, `sha2` (blob ids, ADR-0002; the digests of the server's API keys, ADR-0080),
  `serde`, `serde_json`, `thiserror`, `tracing`, `bytes`, `arc-swap`, `rayon`, `object_store`, `tokio`, `tonic`, `prost`, `tonic-prost` (tonic's prost codec, ADR-0079), `axum`,
  `reqwest` and `ring` (`persia-cloud` only, ADR-0078), `http-body` (`persia-cloud`, and `persia-server` for the body of a response, ADR-0079), `rustls` (`persia-cloud` and the binaries), `unicode-segmentation` (UAX#29), `unicode-normalization` (NFKC) — Unicode data tables are not worth hand-maintaining;
  `libc` and `windows-sys` in `persia-storage` only (its `sys` module wraps them; ADR-0021: OS calls std lacks).
- Binaries (`persia-server`, `persia-cli`) may additionally use: `clap`, `anyhow`, `rustls`, `tokio-rustls` (`persia-server` only: the TLS handshake of its own listener, ADR-0080), `tracing-subscriber`,
  `opentelemetry*`, a Prometheus exporter.
- Dev/bench only: `proptest`, `criterion`, `insta`, `tempfile`, `testcontainers`, `hdrhistogram`; `libfuzzer-sys` in `fuzz/` only.
- Repo tooling only (`xtask`, which counts as a binary): `toml` (ADR-0003); `protox` and `tonic-prost-build` for `cargo xtask proto` (ADR-0079: no `protoc`).
- The allowed list lives in root `[workspace.dependencies]`; `cargo xtask check-deps` rejects any direct dependency not
  declared there, and `deny.toml` bans engines and checks licenses/advisories for the whole graph. See ADR-0001.
- **No async runtime in the embedded stack** (ADR-0064, ROADMAP 0.6.11): `cargo xtask check-deps` also walks the
  resolved dependency graph (normal, build and dev edges) of `persia`, `persia-engine`, `persia-blob`,
  `persia-storage`, `persia-format`, `persia-analysis`, `persia-cli`, `persia-docs` (the guides' doctests) and
  `persia-engine-tests`, and fails if it reaches `tokio`, `async-std`, `smol` or an executor they are built from
  (`ASYNC_RUNTIMES` in `xtask/src/check_deps/no_async.rs`), also transitively and as a dev-dependency. `tokio`, `tonic` and `axum` are for
  `persia-server`; `object_store` needs a runtime, so it cannot be a dependency of an embedded crate either: it, `reqwest`,
  `ring` and `http-body` are for `persia-cloud` only (`http-body` also for `persia-server`), `rustls` for `persia-cloud` and the binaries, `tokio-rustls` for `persia-server` only, and tokio for `persia-cloud` and `persia-server` (`CLOUD_ONLY` in
  `xtask/src/check_deps.rs`; rustls on the ring provider only, `aws-lc-*`, `openssl*` and `native-tls` banned).
- Anything else: justify in the PR. Banned: `tantivy`, `rusqlite`, `rocksdb`, `sled`, any search/KV engine.
- Prefer writing the 100-line primitive (varint, bitpacking, delta coding) over adding a crate.
- **No `build.rs`** (ADR-0003). Generated code (e.g. gRPC stubs for `persia-proto`) is produced by `cargo xtask`, committed, and
  CI fails if regenerating it changes anything. Users must never need `protoc` or other tools to build.
  Data tables use `const fn` or `include_bytes!`. Enforced by `cargo xtask check-deps`.

**Style**
- `rustfmt` defaults, clippy pedantic where practical. Small functions, small modules, no `mod.rs` sprawl.
- Names: `snake_case`, domain terms from SPEC §2 (Segment, Collection, Manifest, Frame, Blob...). Do not invent synonyms.
- Comments explain *why*, not *what*. Link SPEC sections (`// SPEC §5.3`) in format code.
- All docs, comments, commit messages, issues and identifiers are **in English**.

## Testing rules (summary — see `test-writer` and `integration-tester` agents)

- Every item ships with tests in the same PR. Bug fix = failing test first.
- Layers: unit → property (`proptest`) → golden files (`insta`/binary fixtures) → fuzz → integration → synthetic/chaos.
- Anything that parses bytes needs a fuzz target. Anything with a round-trip needs a property test.
- The engine is tested **differentially** against a naive in-memory reference implementation (`persia-engine/tests/reference`).
- Tests are deterministic: seed RNGs, print the seed on failure, no wall-clock sleeps (use injected clocks).

## Workflow

1. Pick one GitHub issue (maps to one ROADMAP leaf). Read the linked SPEC sections first.
2. Use the `implement-issue` skill: plan → implement → tests → review.
3. Work in **batches**: one ROADMAP subsection (e.g. `1.2`) or a few related leaves per session; start a fresh
   session for the next batch (long contexts are what make sessions expensive). Within a batch:
   - Every leaf: own branch and commit, fmt/clippy/tests/Miri pass, and a mutation sanity check of its tests.
   - `test-writer` — only for leaves that parse untrusted bytes, change the on-disk format, or touch durability
     (WAL, commit, recovery, compaction).
   - `code-reviewer` — **once per batch**, over the whole range (`git diff <batch-start>..HEAD`), then one fix-up
     commit. Exception: a leaf that changes the on-disk format or crash safety gets its own review before the next leaf.
   - `integration-tester` — only for items touching storage, durability, server, SDKs, distribution.
   - Leaves stay `[~]` until the batch review passes; then tick them `[x]` and push.
   - **Every implementation session ends with an open PR** (one that changes the repo on a branch; a review-only or
     question-only session reports its findings instead): push the branch, open it with `gh pr create` (description
     as in the `implement-issue` skill), and reply with its link. Unmet DoD items make it a draft that lists them.
4. One issue = one PR = one focused change. Conventional commits (`feat(engine): ...`, `fix(format): ...`).
5. Update `SPEC.md` / ADRs in the same PR when a decision changes.
6. Progress: mark the leaf `[~]` in `ROADMAP.md` when starting, `[x]` when the DoD is met, then run
   `cargo xtask progress --record` and commit `ROADMAP.md`, `PROGRESS.md` and `docs/progress-history.csv` with the change.
   Never tick a leaf whose DoD is not met; add newly discovered work as new ROADMAP leaves instead of hiding it.

## Definition of Done (every issue)

- [ ] Behavior matches SPEC (cite section) or SPEC updated in the same PR
- [ ] fmt, clippy (`-D warnings`), tests, and `cargo deny` pass
- [ ] New tests at the right layers; fuzz target if bytes are parsed
- [ ] No new `unsafe` without `SAFETY` + ADR; no `unwrap` on external data
- [ ] Public API documented; CHANGELOG entry if user-visible
- [ ] Benchmarks added/updated if on a hot path (query, indexing, block decode)
- [ ] Reviewed by `code-reviewer` (in its batch, or alone for format/crash-safety changes) with no unresolved blockers
- [ ] ROADMAP leaf ticked and `PROGRESS.md` regenerated (`cargo xtask progress --check` passes)
- [ ] `just check` passes, the branch is pushed, and the PR is open on GitHub (its link is the last thing reported)

## Things Claude must never do

- Add a search/KV engine dependency, or "temporarily" shell out to one.
- Change the on-disk format without the 4-step format discipline above.
- Skip or weaken a test to make CI green; delete failing tests; add `#[ignore]` without an issue link.
- Swallow errors (`let _ =`) on I/O paths, or fsync "later".
- Invent behavior not in SPEC: ask or propose a SPEC change instead.
- Commit secrets, real credentials, or large binary fixtures (> 1 MB; generate them instead).
- Open files in Zed, an IDE or any other app after a task: report the PR link instead.
