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
   raise, a new `format_minor` or feature flag the release writes, a move of a public dependency, of an exact pin
   (`fst`, `unicode-normalization`) or of the bound of `unicode-segmentation` each need at least a minor. Only fixes that change neither the surface nor the
   format are a patch.
2. **Check the MSRV.** `rust-version` in `Cargo.toml` is not newer than the second-newest stable Rust release today
   ([ADR-0075](./adr/0075-msrv-and-supported-rust-versions-after-publishing.md)). A patch release never changes it.
   Note the Unicode version of the newest stable Rust's std (`char::UNICODE_VERSION`): when it is not the analyzers'
   (`persia_analysis::UNICODE_VERSION`), a build on that Rust reports it at the first open, and the release notes
   say so ([`docs/stability.md`](./stability.md#supported-rust-versions)).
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
6. **Run the checks.** `just check`, `just publish-dry-run` (every package builds on its own), `just package-tests`
   (`cargo test` passes in `persia`'s package) and `just msrv`, then open the release PR. CI runs the same jobs;
   merge when they pass. The website's status text reads the version: on the first release it stops calling the
   crates unpublished (`website/src/status.mjs`), so check its build too.
   The PR changes `Cargo.toml` and `Cargo.lock`, so the `release` workflow runs on it as a dry run
   ([Prebuilt binaries](#prebuilt-binaries)): the ten archives of the new version build, and each binary runs on a
   runner of its target.
7. **Tag.** Tag the merge commit `vX.Y.Z` (annotated) and push the tag. The tag runs the `release` workflow
   ([`.github/workflows/release.yml`](../.github/workflows/release.yml), ROADMAP 10.5.3; see
   [Prebuilt binaries](#prebuilt-binaries)), which fails before it builds anything unless the tag is `v` + the
   workspace's version. It publishes nothing yet: its archives are artifacts of the run, and the signed GitHub Release
   of ROADMAP 10.5.4 will publish them once it exists.
8. **Publish.** From a clean checkout of the tag, with the maintainer's crates.io token:
   `cargo publish --workspace --locked --exclude persia-server --exclude persia-proto`. The server and its protocol
   crate stay off crates.io until they do something (M11; the server binary answers only `--version` until then), and
   stay in the dry run so their packages keep building. Cargo publishes the crates in dependency order and waits for
   each to be available before the next. A crate that fails stops the run; fix forward with a patch release, since a
   published version cannot be replaced.

## Prebuilt binaries

The `release` workflow builds `persia` (the `persia-cli` crate) and `persia-server` with the pinned toolchain, each on
a GitHub-hosted runner of its target, never cross-compiled:

| Target | Runner | Archive |
|---|---|---|
| `x86_64-unknown-linux-gnu` | `ubuntu-24.04`, in a glibc 2.28 container | `.tar.gz` |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm`, in a glibc 2.28 container | `.tar.gz` |
| `x86_64-apple-darwin` | `macos-26-intel` | `.tar.gz` |
| `aarch64-apple-darwin` | `macos-26` | `.tar.gz` |
| `x86_64-pc-windows-msvc` | `windows-2025` | `.zip` |

One archive per binary and target, ten in all, named `<binary>-vX.Y.Z-<target>.tar.gz` (`.zip` for Windows): for
example `persia-v0.1.0-aarch64-apple-darwin.tar.gz`. Each holds one directory named like the archive, with the binary,
`LICENSE` and `NOTICE`. Each build job unpacks its archives and runs the binaries: `persia --version` must print
`persia X.Y.Z` and `persia-server --version` `persia-server X.Y.Z`. A last job checks that the ten archives are there,
with those three files each and nothing else.

### Linux: the glibc floor

The Linux binaries need **glibc 2.28 or newer** (ROADMAP 10.5.15; `GLIBC_FLOOR` in `scripts/dist.sh`). That is the
glibc of RHEL 8 and its rebuilds; Debian 11, Ubuntu 20.04, Amazon Linux 2023 and every later release of those have a
newer one. Rust's targets also need Linux 3.2 (`x86_64`) or 4.1 (`aarch64`); no kernel older than the runners' was
tried.

- **How the build reaches it.** A binary needs the glibc it was linked against, or an older one. The two Linux jobs
  therefore build in a container whose glibc is 2.28: pypa's `quay.io/pypa/manylinux_2_28_<arch>` (AlmaLinux 8, with
  the C compiler the zstd library needs), pinned by digest in the workflow. The image has no rustup, so the job
  downloads `rustup-init` of the version the workflow names and checks it against the SHA-256 the workflow holds for
  its target, then installs the pinned toolchain as every other job does. Each binary's `--version` run happens in
  that container, so on glibc 2.28 itself.
- **How it is enforced.** `scripts/dist.sh` reads the dynamic symbols of each Linux binary (`objdump -T`), where it is
  built and again in the last job on the binary as packaged, and fails when one asks for a glibc newer than the
  floor, or when `objdump` is missing. A weak reference counts: a binary whose only newer reference was weak did not
  start on an older glibc. `scripts/dist.sh glibc` is that check alone, reading a symbol table on its input.
- **Moving it.** Raising the floor is a change of `GLIBC_FLOOR`, of the two images and of this section, and belongs
  in the release notes. A newer image of the same glibc is a new digest (and its tag in the comment beside it); a
  newer rustup is `RUSTUP_VERSION` and the two checksums from
  `https://static.rust-lang.org/rustup/archive/<version>/<target>/rustup-init.sha256`. `cargo test -p xtask` holds
  the image's name to the floor and to each target's architecture, and the page to the number.
- **What it leaves out.** The binaries are dynamically linked (`libc`, `libm`, `libgcc_s`, and `libpthread` and
  `libdl`, which a link against a glibc older than 2.34 still names). They do not start on a musl system (Alpine) or
  in an image without `libgcc_s` (`busybox`, distroless `base`). There is no static musl archive: a musl build of
  both binaries was static and started everywhere it was tried, and was slower in `persia bench` (200 000 documents: indexing 11 % to
  14 %, the median phrase query 57 % to 69 %, the median term query 3 % to 11 %), so it is a decision of its own
  (ROADMAP 10.5.21).

### Windows: the C runtime

The Windows binaries link the C runtime **statically** (`+crt-static`, ROADMAP 10.5.16). They need no
Visual C++ Redistributable, and import only DLLs that are parts of Windows (Rust's target supports Windows 10 and
Windows Server 2016, and later): `kernel32.dll`, `ntdll.dll`, `bcryptprimitives.dll` and
`api-ms-win-core-synch-l1-2-0.dll`.

- **Where it is set.** `scripts/dist.sh` gives rustc `-C target-feature=+crt-static` for the Windows target, through
  cargo's variable for a target's flags, for the release build only; the zstd C library follows it. CI's Windows
  tests, a contributor's build and `cargo install persia-cli` keep Rust's default, the dynamic runtime. Cargo takes
  rustc flags from `RUSTFLAGS` and its other variables before that one, so the script refuses to package, for any
  target, while one of them is set.
- **How it is enforced.** The script lists the DLLs each `.exe` imports (`objdump -p`) on the Windows runner, before
  it archives anything, and again in the last job on the `.exe` as packaged, and fails on a name outside the list
  above (`WINDOWS_DLLS`), on a delay-loaded DLL, or without a tool to read them. `scripts/dist.sh imports` is that
  check alone, reading the headers on its input. It sees what the program is linked against; a DLL a program loads
  while it runs (std loads `dbghelp.dll` to print a backtrace) is not in that table.
- **Adding a DLL.** A binary that starts to need another part of Windows (std's networking imports `ws2_32.dll`)
  fails the build until its name is in `WINDOWS_DLLS` and in the list above. A C runtime DLL (`vcruntime140.dll`,
  `api-ms-win-crt-*.dll`) is not added while this decision stands.
- **What it costs.** The C runtime inside an `.exe` is the one of the Visual Studio the runner had on the day of the
  build (the build job's log names the image; MSVC 14.52 on 2026-12-12), and a fix to it reaches users only in a new
  release. Microsoft recommends the redistributable for that reason.
- **What is not shown.** The runner has the redistributable installed, so the `--version` run there does not show a
  start without it: the import table is the evidence (ROADMAP 10.5.22).

The workflow runs on a version tag (step 7), and as a **dry run** of the workspace's version, with no tag: on a pull
request that changes the workflow, `scripts/dist.sh`, `Cargo.toml`, `Cargo.lock` or `rust-toolchain.toml` (so on every
release PR, step 6), and by hand on any branch (Actions, `release`, "Run workflow"). Tag or dry run, it publishes
nothing: its token only reads the repository, and the archives stay with the run for 7 days.

`just dist` builds and checks the two archives of your machine's target the same way, with the same script
(`scripts/dist.sh`), under `target/dist/`. On Linux it fails, before it archives anything, on a machine whose glibc is
newer than the floor, since such a binary is not a release binary: run it in the image the workflow names to get one.

Known limits of these archives, each a ROADMAP leaf: there is no static musl archive for Linux (10.5.21); the Windows
binaries were not started on a Windows without the Visual C++ runtime (10.5.22); the macOS binaries are not signed or
notarized (10.5.17); and two runs do not produce the same bytes (10.5.18).
