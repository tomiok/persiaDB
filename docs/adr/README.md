# Architecture decision records

An ADR records one significant decision: the context, what we chose, and what it costs.
SPEC.md says *what* the system does; ADRs say *why* it is that way and what was rejected.

## When to write one

- Any change to the on-disk format (required by CLAUDE.md "Format discipline", together with a SPEC update,
  a version or flag bump and a golden test).
- Resolving an open question in SPEC §18.
- Adding a dependency outside the allowed list, or new `unsafe` (CLAUDE.md "Safety").
- Any decision a future contributor would otherwise re-litigate.

## Process

1. Copy [`0000-template.md`](./0000-template.md) to `NNNN-short-title.md`, using the next free number.
2. Open it with `Status: proposed` in the same PR as the change it justifies (or alone, for a pure decision).
3. On merge it becomes `accepted`. ADRs are never edited afterwards except for status: to change a decision,
   write a new ADR and mark the old one `superseded by ADR-XXXX`.
4. Add it to the index below and link it from the SPEC section it affects.

## Index

| ADR | Title | Status |
|---|---|---|
| [0001](./0001-own-engine-and-allowed-dependencies.md) | Own search engine, and a closed list of allowed dependencies | accepted (amended by 0003 and 0078) |
| [0002](./0002-blob-hash-sha256.md) | Blobs are identified by SHA-256 | accepted |
| [0003](./0003-rust-tooling-and-no-build-scripts.md) | Repo tooling in Rust (`xtask`), and no build scripts | accepted (amended 2026-12-13: shellcheck and actionlint as pinned downloads of `scripts/lint.sh`, ROADMAP 10.5.24; 2026-12-14: PowerShell and PSScriptAnalyzer as pinned downloads of `scripts/powershell.sh`, ROADMAP 10.5.7; 2026-12-19: `scripts/tap.sh`, a script the Homebrew tap's workflow runs, which pins no tool, ROADMAP 10.5.6; 2026-12-24: `cargo xtask proto` generates the server protocol's code with protox and tonic-prost-build, tooling-only crates, no `protoc`, ROADMAP 13.0.2, 13.0.3, ADR-0079) |
| [0004](./0004-integer-block-codecs.md) | Integer block codecs (delta, bit-packing, postings blocks, FOR) | accepted |
| [0005](./0005-block-compression-codecs.md) | Block compression codecs and the decompression-bomb guard | accepted |
| [0006](./0006-block-framing.md) | Block framing of segment sections | accepted |
| [0007](./0007-container-header-and-superblock.md) | Container header and superblock validation | accepted (amended by 0008) |
| [0008](./0008-superblock-geometry-and-page-size.md) | Superblock slots on separate pages, advisory page size, monotonic format minor | accepted |
| [0009](./0009-frame-validation-and-scan-end.md) | Frame validation, scan end classes and compressed frame payloads | accepted |
| [0010](./0010-mmap-unsafe-boundary-and-sigbus.md) | The memory-mapping unsafe boundary and the SIGBUS strategy | accepted (amended by 0016, 0017) |
| [0011](./0011-blob-ref-encoding.md) | `BlobRef` value limits and binary encoding | accepted |
| [0012](./0012-local-backend-layout.md) | Local backend layout: encoded file names, directory marker, link-based `put_if_absent` | accepted (amended by 0016, 0019) |
| [0013](./0013-frame-seq.md) | `frame_seq` numbers a container's frames contiguously; the superblock anchors it | accepted |
| [0014](./0014-corrupt-tail-quarantine.md) | A read-write open quarantines a corrupt tail unless it may hold acknowledged writes | accepted (amended 2026-11-30: a cut commit's Segment or TombstoneSidecar frame after the stop is never acknowledged, a Manifest frame still refuses, ROADMAP 15.2.27) |
| [0015](./0015-header-never-rewritten-in-place.md) | The header page is never rewritten in place; `format_minor` is recorded by rewrites | accepted |
| [0016](./0016-windows-behavior-and-platform-durability.md) | Windows behavior and platform durability | accepted (amended by 0021) |
| [0017](./0017-mapped-container-reads.md) | Mapped container reads: an opt-in window over the committed frames | proposed (amended by 0021; decision 4 by 0073: a committed segment frame is read by ranges) |
| [0018](./0018-embedded-sdk-bindings.md) | Embedded Go and TypeScript bindings share one C ABI | proposed (amended 2026-11-13: optional `persia_purego` tag; amended 2026-11-16: in-process core is v1.0, ROADMAP 14.6) |
| [0019](./0019-sweeping-temporary-files.md) | Stale temporary files are swept under their lock, on request only | proposed |
| [0020](./0020-cli-depends-on-storage.md) | The `persia` CLI may depend on `persia-storage` directly | proposed |
| [0021](./0021-os-calls-for-file-system-type-and-identity.md) | `libc` and `windows-sys` for the file system type and the Windows file identity | proposed (amended 2026-12-05: a positional read into uninitialized memory, ROADMAP 15.2.45; 2026-12-06: asking the kernel to read a range ahead, ROADMAP 15.2.49) |
| [0022](./0022-schema-model-and-hash.md) | Collection schema model, strict JSON and the schema hash | proposed |
| [0023](./0023-document-model-and-encoding.md) | Document model, canonical floats and the CBOR document encoding | proposed |
| [0024](./0024-manifest-encoding-and-commit-diffs.md) | Manifest encoding and commits as diffs | proposed |
| [0025](./0025-unicode-version-bumps-of-builtin-analyzers.md) | Unicode version bumps give changed built-in analyzers new versions; superseded ones keep working | proposed (amended 2026-12-12: a build checks its tables, ROADMAP 10.5.13; 2026-12-20: the move to Unicode 18.0.0, version 2 of seven analyzers, the report's warning side as a probe build, ROADMAP 10.5.19; `persia stats` marks fields on a superseded version, ROADMAP 10.5.51) |
| [0026](./0026-counting-allocator-in-tests.md) | A counting global allocator in allocation tests | proposed |
| [0027](./0027-segment-footer-and-sections.md) | Segment footer, section kinds and section encodings | proposed (amended 2026-12-01: `IdList` and `BlobRefs` blocks uncompressed, ROADMAP 15.2.26; 2026-12-05: FSTs checked at first use, ROADMAP 15.2.13, ADR-0072) |
| [0028](./0028-wal-chunks-and-replay.md) | WAL chunks, durability levels and replay | proposed |
| [0029](./0029-local-flush-commit-and-snapshots.md) | Local flush, commit and snapshot publication | proposed (decisions 7 and 8 amended by 0073: a segment frame checked by its header and inner checksums) |
| [0030](./0030-tombstone-sidecars.md) | Tombstone sidecars, and upserts and deletes through the commit | proposed |
| [0031](./0031-tiered-merge-policy-and-merger.md) | Tiered merge policy, and a merger that fills a segment builder | proposed |
| [0032](./0032-background-merges-and-obsolete-objects.md) | Background merges, and obsolete objects freed by reference counting | proposed |
| [0033](./0033-open-sequence-read-only-opens-and-flushes-during-replay.md) | Open sequence, read-only opens, and flushes during replay | proposed |
| [0034](./0034-blob-upload-staging-and-expected-id.md) | Blob upload staging, binding, and the expected-id API | accepted (amended by 0051; amended 2026-11-26: reads check a reference as caller input, ROADMAP 10.1.33; amended by 0079: the gRPC expected id) |
| [0035](./0035-blob-manifest-encoding.md) | Blob manifest encoding | accepted (amended by 0041, 0050; amended 2026-11-26: reads check a reference as caller input, ROADMAP 10.1.33) |
| [0036](./0036-term-proximity-scoring.md) | Term proximity scoring: pair distance of adjacent required words, bound-safe, off by default | accepted |
| [0037](./0037-relaxation-cascade-and-level-rank-key.md) | The relaxation cascade, and a rank key led by the level | proposed |
| [0038](./0038-l2-drop-terms-ladder-and-term-importance.md) | L2 `drop_terms`: a `minimum_should_match` ladder ordered by term importance | proposed |
| [0039](./0039-l1-synonyms-runs-alternatives-and-cuts.md) | L1 `synonyms`: runs of whole clauses, phrase alternatives, one step, and cuts in group order | proposed |
| [0040](./0040-l3-prefix-one-step-over-analyzed-terms.md) | L3 `prefix`: one step over the analyzed terms, the last one always, stacking fields exact | accepted (amended by 0046, 0057) |
| [0041](./0041-blob-chunk-size-floor.md) | A writer's blob chunk size has a 64 KiB floor; the encodings keep `1..=64 MiB` | accepted |
| [0042](./0042-l4-fuzzy-one-step-length-policy-and-corrections.md) | L4 `fuzzy`: one step over L3's terms, a length-based distance, and corrections of missing words | proposed (amended by 0046) |
| [0043](./0043-relaxed-response-states-the-hit-step.md) | A relaxed response states the text of its hit step, the last step that found a hit | proposed |
| [0044](./0044-l5-fallback-static-rank-then-index-recency.md) | L5 `fallback`: the collection's static rank, then index recency, flagged in the response | proposed (amended by 0047, 0048) |
| [0045](./0045-request-relax-options-and-cursor-settings.md) | A request's `relax` options: every key, merged one at a time, and cursors that record the settings | proposed (amended by 0047) |
| [0046](./0046-typo-and-exactness-tiers-as-cascade-steps.md) | Typo and exactness tiers are steps of the cascade, by the most edits any one word needs | proposed |
| [0047](./0047-filter-relaxation-as-a-last-step.md) | Filter relaxation (`filters: "last_resort"`) is one last step, L0 without its root filters | proposed (amended by 0048) |
| [0048](./0048-request-filter-kept-beside-the-compilation.md) | The request filter is kept beside the compiled query, which is replaced only through it | proposed |
| [0049](./0049-blob-pack-layout-and-durability.md) | Blob pack: layout, per-blob durable bind, recovery with roll-forward, pack generation | proposed |
| [0050](./0050-remote-blob-layout-transfers-resume-and-inline-blobs.md) | Remote blob layout: keys, parallel transfers, resume, inline small blobs, object times | accepted |
| [0051](./0051-blobs-with-documents-internal-api-pins-and-ordering.md) | Blobs with documents: the internal put_blob/put API, the pin set, and the blob-before-document order | accepted |
| [0052](./0052-blob-garbage-collection-mark-sweep-and-pack-rewrite.md) | Blob garbage collection: the mark, the sweep and the pack rewrite | accepted |
| [0053](./0053-blob-wiring-writer-proof-and-resume-api.md) | Blob wiring, writer proof and resume API: the pack opens read-write with the container's `WriterProof`, a read-only database opens it read-only, `verify` scans checksums by default, a resume token comes from `put_blob`'s error | accepted |
| [0054](./0054-blob-pack-reader-leases.md) | Reader leases on the local blob pack: one locked 64-byte lease per read-only handle in `<name>.persia.blobs.leases/`; GC does not sweep while a live lease is not at the committed seq | accepted |
| [0055](./0055-search-aggregations-and-derived-fields.md) | Search aggregations and derived fields | proposed |
| [0056](./0056-hard-filters-soft-filters-and-a-callers-required-clauses.md) | Relaxation never drops a hard filter or a caller's required clause; `soft_filter` holds what `last_resort` may drop | proposed |
| [0057](./0057-l3-last-term-minimum-length.md) | L3 expands the last term from 2 characters (amends 0040 item 4) | proposed |
| [0058](./0058-cache-l1-alternatives-per-default-fields.md) | Cache L1's compiled alternatives per set of default fields (the last 4), not lazy: `Compiled` unchanged | proposed |
| [0059](./0059-schemas-name-registered-analyzers.md) | Schemas name registered analyzers with the built-in naming and bytes; the open checks its registry, `verify` skips their analysis | proposed |
| [0060](./0060-refreshing-a-read-only-database-in-place.md) | Refreshing a read-only database in place: reopen the container, replay only the WAL past the chunks already replayed while they are still the first ones found (by content past `log_end`) and no collection changed, else reload; one atomic swap | proposed |
| [0061](./0061-facets-under-relaxation-and-their-cache.md) | Facets under relaxation count the steps a page of every hit builds, once per query (a per-snapshot cache) | proposed |
| [0062](./0062-request-json-typed-request-and-cursor-token.md) | The request JSON is parsed in the engine into one typed request that one function runs (so `filter` stays hard); a cursor crosses JSON as an opaque, versioned, checksummed token | proposed |
| [0063](./0063-public-surface-of-the-embedded-api.md) | The public surface of the embedded API: facade types, a fixed re-export list of engine value types, one opaque error with stable codes | proposed |
| [0064](./0064-embedded-api-threads-and-async.md) | Threads of the embedded API: one maintenance thread per read-write `Db`, `close` joins and `Drop` waits 5 s then detaches; no async runtime in the embedded stack, and a runtime-agnostic async API we own (wave 8) | proposed (amended 2026-11-30: the search pool is the engine's own, four threads, ROADMAP 15.2.23; its cloud consequence resolved by 0078) |
| [0065](./0065-response-json-and-projection-key.md) | The response JSON, written by the engine beside the request JSON; the request's `projection` key (`"all"`, `"none"` or a list of names); a request of L0 alone counts in the relaxation metrics on the plain search | proposed |
| [0066](./0066-l5-fallback-past-the-budget.md) | L5 `fallback` runs past the relaxation budget when the page would otherwise be empty, bounded by the request's deadline; the page stays truncated | proposed |
| [0067](./0067-backup-of-a-live-database.md) | Backing up a live database: committed images taken under the writer mutex (a commit, then compaction and GC held), copied without it from second handles, written new and linked pack first | proposed |
| [0068](./0068-compaction-only-open.md) | A compaction-only open (`CompactOnlyDatabase`): the writer's recovery with no-token stand-ins for the analyzers it lacks, refusing any flush of a collection they indexed; what `persia compact` opens | proposed (amended 2026-11-27: a pre-scan refuses a WAL with a pending record of a skipped collection, ROADMAP 10.4.8) |
| [0069](./0069-mark-only-open.md) | A mark-only open (`MarkOnlyDatabase`): the compaction-only open's recovery, offering GC's mark and the pack's writer proof; what `persia gc` opens, so it collects a database whose schema names a registered analyzer | proposed (amended 2026-11-27: a WAL record of a skipped collection refuses the open before its replay, ROADMAP 10.4.8) |
| [0070](./0070-block-cache-default-size.md) | The block cache default, measured on the 200k and 500k tiers: half the container's length at the open, at least 64 MiB (every projection cached, memory in proportion to the index the cost); a set size taken as it is | proposed (amended 2026-11-30: a fixed 64 MiB became the rule after the 500k grid, ROADMAP 15.2.25) |
| [0071](./0071-skip-entries-carry-bounding-pairs.md) | Skip entries carry the block's bounding pairs (up to four `(tf, norm)` pairs covering every document, the frontier merged by a max-min DP), behind `incompat_flags` bit 0 `skip_pairs`; old 40-byte entries still read | proposed |
| [0072](./0072-fst-checks-at-first-use.md) | A database's open leaves each FST's structure and values to its first use (a term lookup, an id lookup, `verify`); segments published after the open, and a merge's inputs, are checked at once; the open keeps every CRC and the structural checks of the footer, sections and tables | proposed (amended 2026-12-05: a node that holds no keys is corruption, ROADMAP 15.2.48; a merge's output checked once, 15.2.47) |
| [0073](./0073-segment-frames-read-by-ranges.md) | A committed segment frame is read by ranges: the open checks its header against the manifest entry (magic, kind, `flags` 0, `payload_len`) and the inner checksums (footer, block tables, raw sections, first record blocks), blocks at their first read; the frame CRC and the segment padding are checked by verification; crash recovery unchanged | proposed (amended 2026-12-06: the read path asks the OS for its blocks ahead, ROADMAP 15.2.49) |
| [0074](./0074-explicit-or-in-user-text.md) | Explicit `OR` in user text: ASCII-capital `OR` between non-excluded clauses, binding tighter than AND; each group one root `must` entry `bool { should, minimum_should_match: 1 }`; a stray `OR` left out; a cut keeps or drops a group whole; one required clause to every relaxation level, L3/L4 rewrite its word operands; cursor token version 3 | proposed |
| [0075](./0075-msrv-and-supported-rust-versions-after-publishing.md) | The MSRV after the first publish: `rust-version`, stated in `docs/stability.md`, may be older than the pin, never newer; never newer than the second-newest stable at a release; raised only in a minor release; CI's `msrv` job checks every target with it and tests with it once it is not the pin; the exact pins of `fst` and `unicode-normalization` stay | proposed (amended 2026-12-12: `unicode-segmentation` bounded to `~1.13.3`, std's tables reported, ROADMAP 10.5.13; 2026-12-20: MSRV 1.100.0, `=0.1.26` and `~1.14.0`, what the release after a pre-release may move, ROADMAP 10.5.19) |
| [0076](./0076-release-versioning-and-publish-dry-run.md) | One release version for every crate, internal dependencies pinned exactly (`=X.Y.Z`), `publish = true` with the never-published members writing their own `false`, `persia`'s self dev-dependency path-only, crates.io metadata checked, CI's `cargo publish --dry-run --workspace`, and the changelog's shape checked | proposed (amended 2026-12-12: prebuilt binaries, ROADMAP 10.5.3; `persia`'s tests build and pass from its package, ROADMAP 10.5.14; the glibc floor of the Linux archives, ROADMAP 10.5.15; the static C runtime of the Windows archives, ROADMAP 10.5.16; amended 2026-12-13: a start on a Windows without the Visual C++ runtime, ROADMAP 10.5.22; the macOS install paths without a Developer ID, ROADMAP 10.5.17; a manual workflow that runs them against a published Release, ROADMAP 10.5.17; the first release `v0.1.0-alpha`, ROADMAP 10.5.2; amended 2026-12-14: the first release made, ROADMAP 10.5.2; the first run of `macos-install`, ROADMAP 10.5.17; the label "Alpha" and the freeze of a format version a pre-1.0 release writes, ROADMAP 10.5.27, 10.5.28) |
| [0077](./0077-release-checksums-and-keyless-signatures.md) | A release is the ten archives, `SHA256SUMS` and a keyless Sigstore signature (`<file>.sigstore.json`, cosign) of the checksum file and of each archive; the public material is the workflow's identity on the release's tag, in `docs/releasing.md`; a signing run checks its own files with the documented command and a changed byte fails both; a dry run signs only on a pull request that changes the workflow or the script, or on a manual run; `id-token: write` in `sign` only, `contents: write` in `release` only and on a tag only; the Release is a draft that is downloaded and checked before it is published; ROADMAP 10.5.4 ticked on the first tag | proposed (amended 2026-12-13: who may make a release, two tag rulesets for `v*` and immutable releases, applied by the maintainer and read by `cargo xtask release-settings`, ROADMAP 10.5.23; amended 2026-12-14: the first tag, the settings and the release run, ROADMAP 10.5.23, 10.5.4; amended 2026-12-19: the Homebrew tap's formulae take their `sha256` from the signed `SHA256SUMS`, written by `scripts/tap.sh`, which the tap's own workflow runs, with no secret, ROADMAP 10.5.6; 2026-12-19, the second: a run with another `ref` commits nothing on the tap's `main`, and CI downloads `persia-server`'s archive, ROADMAP 10.5.48 and 10.5.49) |
| [0078](./0078-cloud-backends-in-persia-cloud.md) | Cloud backends live in `persia-cloud` (`publish = false`), outside the embedded stack: object_store on a tokio `current_thread` runtime built, driven and dropped only on the store's own `persia-cloud-io` thread, behind the synchronous `Storage`; calls spawn and wait on a std channel (never `block_on`), a dead driver or a fork fails a call, `Drop` waits 5 s then detaches; Persia's own reqwest client (rustls on ring, retries off), so Persia's `RetryPolicy` is the only retry loop and no aws-lc; how `persia` reaches it is decided at 12.3/12.5; ADR-0064 item 10 unchanged | proposed |
| [0079](./0079-server-protocol-v1.md) | Server protocol v1: package `persia.v1`, one `PersiaService` (SPEC §12.2); the SPEC's JSON (schema, document, search request and response) travels as proto3 `string` fields inside a small typed layer, with a typed `BlobRef` whose `user_meta` is repeated entries; unary blob calls, streamed ones added later as new calls; code generated by `cargo xtask proto` with `protox` and `tonic-prost-build` (tooling only, no `protoc`), committed, and checked by an xtask unit test | proposed |
