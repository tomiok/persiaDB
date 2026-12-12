# Releasing Persia DB

The checklist a release follows, in order. What a version number promises is [`docs/stability.md`](./stability.md);
how the crates are versioned and published is [ADR-0076](./adr/0076-release-versioning-and-publish-dry-run.md).
Nothing is released yet: the first release is `v0.1.0-alpha` (ROADMAP 10.5.2).

Every published crate (`persia-format`, `persia-storage`, `persia-analysis`, `persia-engine`, `persia-blob`,
`persia`, `persia-proto`, `persia-server`, `persia-cli`) has the workspace's version and is released with the others;
`persia-server` and `persia-proto` stay off crates.io until M11 (step 8).
No crates.io token lives in the repository or in CI: the maintainer publishes, in step 8.

## Checklist

1. **Pick the version.** Read the `[Unreleased]` section of `CHANGELOG.md` against
   [`docs/stability.md`](./stability.md). A change that breaks the Rust API of `persia`, the HTTP API or reading a
   released format version needs a major release (before 1.0, a `0.x` minor). An addition, a deprecation, an MSRV
   raise, a new `format_minor` or feature flag the release writes, a move of a public dependency or of an exact pin
   (`fst`, `unicode-normalization`) each need at least a minor. Only fixes that change neither the surface nor the
   format are a patch.
2. **Check the MSRV.** `rust-version` in `Cargo.toml` is not newer than the second-newest stable Rust release today
   ([ADR-0075](./adr/0075-msrv-and-supported-rust-versions-after-publishing.md)). A patch release never changes it.
3. **Bump the version.** Set `version` in `[workspace.package]` and the `=X.Y.Z` requirement of every internal entry of
   `[workspace.dependencies]` to the new version, then run `cargo update --workspace` so `Cargo.lock` follows.
   `cargo test -p xtask` fails while a pin and the version differ.
4. **Supported versions.** Update the table in [`SECURITY.md`](../SECURITY.md) and the same table in
   [`docs/stability.md`](./stability.md#supported-versions), following the policy above it: add the new release
   line (`MAJOR.MINOR.x`) when the release starts one, and remove or date the lines whose support ends with it.
   `cargo test -p xtask` fails when the line of the workspace's version is missing from the table in `SECURITY.md`, or
   when the two tables differ.
5. **Close the changelog section.** In `CHANGELOG.md`, turn `## [Unreleased]` into `## [X.Y.Z] - YYYY-MM-DD` (the
   day of the tag), merge its repeated subsections into one each, in the order of the file's closing comment, and
   name the format version the release writes under **Format**. Add an empty `## [Unreleased]` above it and the link
   references at the end of the file:
   `[Unreleased]: https://github.com/tomiok/persiaDB/compare/vX.Y.Z...HEAD` and
   `[X.Y.Z]: https://github.com/tomiok/persiaDB/releases/tag/vX.Y.Z`. `cargo test -p xtask` checks the shape and that
   the workspace's version has its section.
6. **Run the checks.** `just check`, `just publish-dry-run` (every package builds on its own) and `just msrv`, then
   open the release PR. CI runs the same jobs; merge when they pass. The website's status text reads the version: on
   the first release it stops calling the crates unpublished (`website/src/status.mjs`), so check its build too.
7. **Tag.** Tag the merge commit `vX.Y.Z` (annotated) and push the tag. The release workflow of ROADMAP 10.5.3 and
   the signed GitHub Release of 10.5.4 hang off that tag once they exist.
8. **Publish.** From a clean checkout of the tag, with the maintainer's crates.io token:
   `cargo publish --workspace --locked --exclude persia-server --exclude persia-proto`. The server and its protocol
   crate stay off crates.io until they do something (M11; the server binary exits with an error until then), and
   stay in the dry run so their packages keep building. Cargo publishes the crates in dependency order and waits for
   each to be available before the next. A crate that fails stops the run; fix forward with a patch release, since a
   published version cannot be replaced.
