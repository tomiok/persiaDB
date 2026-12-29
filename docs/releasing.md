# Releasing Persia DB

The checklist a release follows, in order. What a version number promises is [`docs/stability.md`](./stability.md);
how the crates are versioned and published is [ADR-0076](./adr/0076-release-versioning-and-publish-dry-run.md).
The first release is `v0.1.0-alpha` (ROADMAP 10.5.2), tagged, published as a GitHub Release and published to
crates.io on 2026-12-14: what its tag showed that no dry run could, and what is still unshown, is
[What no dry run shows](#what-no-dry-run-shows).

Every crate with `publish = true` (`persia-format`, `persia-storage`, `persia-analysis`, `persia-engine`, `persia-blob`,
`persia`, `persia-proto`, `persia-server`, `persia-cli`) has the workspace's version and is released with the others;
`persia-server` and `persia-proto` stay off crates.io until authentication and limits land (ROADMAP 13.0.11,
13.0.12; step 8). No crates.io token lives in the repository or in CI: the maintainer publishes, in step 8.

## Checklist

1. **Pick the version.** Read the `[Unreleased]` section of `CHANGELOG.md` against
   [`docs/stability.md`](./stability.md). A change that breaks the Rust API of `persia`, the HTTP API or reading a
   released format version needs a major release (before 1.0, a `0.x` minor). An addition, a deprecation, an MSRV
   raise, a new `format_minor` or feature flag the release writes, a move of a public dependency, of an exact pin
   (`fst`, `unicode-normalization`) or of the bound of `unicode-segmentation` each need at least a minor. After a
   pre-release, its normal version or a later pre-release of it may raise the MSRV, move the exact pin and the
   bound, and add analyzer versions
   ([ADR-0075](./adr/0075-msrv-and-supported-rust-versions-after-publishing.md), amended 2026-12-20). Only fixes
   that change neither the surface nor the format are a patch. An entry `` - **Breaking** (...) `` that names `persia` is a break of its Rust API (a break of
   the format or of a wire encoding names the crate that owns it, such as `persia-engine`): CI's `semver` job let it
   pass on that declaration, and fails the release PR whose version does not carry the bump it needs, except after a
   pre-release, when the tool reads `0.1.0` or a later pre-release of `0.1.0-alpha` as a major release
   ([docs/stability.md](./stability.md#the-rust-api)): then the bump is this step's alone to get right.
2. **Check the MSRV.** `rust-version` in `Cargo.toml` is not newer than the second-newest stable Rust release today
   ([ADR-0075](./adr/0075-msrv-and-supported-rust-versions-after-publishing.md)). A patch release never changes it.
   Note the Unicode version of the newest stable Rust's std (`char::UNICODE_VERSION`): when it is not the analyzers'
   (`persia_analysis::UNICODE_VERSION`), a build on that Rust reports it at the first open, and the release notes
   say so ([`docs/stability.md`](./stability.md#supported-rust-versions)).
3. **Bump the version.** Set `version` in `[workspace.package]` and the `=X.Y.Z` requirement of every internal entry of
   `[workspace.dependencies]` to the new version, then run `cargo update --workspace` so `Cargo.lock` follows, and
   the same with `--manifest-path fuzz/Cargo.toml` and with `--manifest-path benches/compare/Cargo.toml`: those two
   workspaces have lock files of their own that name the crates' version. `cargo test -p xtask` fails while a pin
   and the version differ, and CI fails while either of the two other lock files is stale: the `deny` job reads both
   with `--locked`, as the `lint` job's clippy reads `fuzz/Cargo.lock`, and each names the file it cannot update
   (ROADMAP 10.5.53).
4. **Supported versions.** Update the table in [`SECURITY.md`](../SECURITY.md) and the same table in
   [`docs/stability.md`](./stability.md#supported-versions), following the policy above it: add the new release
   line (`MAJOR.MINOR.x`) when the release starts one, and remove or date the lines whose support ends with it.
   `cargo test -p xtask` fails when the line of the workspace's version is missing from the table in `SECURITY.md`, or
   when the two tables differ.
5. **Close the changelog section.** In `CHANGELOG.md`, turn `## [Unreleased]` into `## [X.Y.Z] - YYYY-MM-DD` (the
   day of the tag), merge its repeated subsections into one each, in the order of the file's closing comment, and
   name the format version the release writes under **Format**. What a reader of the GitHub Release must see goes
   first, as paragraphs between the section's heading and its first subsection: long notes are cut (step 7), so
   `[0.1.0-alpha]` starts there with its notice that the format is unstable. An entry that says "not released yet"
   is reworded: the section is read as the release. So is an entry whose sentence waits on a ROADMAP leaf that is
   done by now ("until ROADMAP x", "stays open", "is planned", "not ... yet"): search the section for them and
   reword each whose leaf is `[x]`, since a released section is not edited afterwards (`[0.1.0-alpha]` kept five
   such sentences and a sixth already stale, one of the six within its notes). Add an empty `## [Unreleased]` above
   it and the link references at the end of the file:
   `[Unreleased]: https://github.com/tomiok/persiaDB/compare/vX.Y.Z...HEAD` and
   `[X.Y.Z]: https://github.com/tomiok/persiaDB/releases/tag/vX.Y.Z`. `cargo test -p xtask` checks the shape and that
   the workspace's version has its section. If the tag will be pushed on another day than the section says, correct
   the date on `main` first, and tag the commit that has the correction (step 7). The `[Unreleased]` the release PR
   leaves is empty, and nothing else merges between it and the tag: CI's `semver` job checks the release PR only
   while `[Unreleased]` declares no break, and reads a break declared after the merge as one of the next release
   ([docs/stability.md](./stability.md#the-rust-api)). Empty the list of accepted snapshot changes too,
   `scripts/semver-accepted.txt` (ROADMAP 10.5.32): remove its entries and keep its header. The release's snapshot
   has the lines they accepted, so after the release they would be stale; the `semver` job fails the release PR while
   the list has an entry.
6. **Run the checks.** `just check`, `just publish-dry-run` (every package builds on its own), `just package-tests`
   (`cargo test` passes in `persia`'s package) and `just msrv`, then open the release PR. CI runs the same jobs;
   merge when they pass. The website's status text reads the version (`website/src/status.mjs`), so check its build
   too.
   The PR changes `Cargo.toml` and `Cargo.lock`, so the `release` workflow runs on it as a dry run
   ([Prebuilt binaries](#prebuilt-binaries)): the ten archives of the new version build, each binary runs on a
   runner of its target, `SHA256SUMS` is written and checked, and the release notes are read from the new section
   of `CHANGELOG.md` (the first job's summary gives their size). A release PR signs nothing
   ([Checksums and signatures](#checksums-and-signatures)).
7. **Tag.** First read the repository's settings: `cargo xtask release-settings --check` must pass
   ([Who may make a release](#who-may-make-a-release)), where the maintainer applied them before the first tag.
   Then tag the merge commit `vX.Y.Z` (annotated) and push the tag, one tag in a push. The tag runs the
   `release` workflow ([`.github/workflows/release.yml`](../.github/workflows/release.yml); see
   [Prebuilt binaries](#prebuilt-binaries)), which fails before it builds anything unless the tag is `v` + the
   workspace's version and `CHANGELOG.md` has that version's section. It builds the ten archives, writes
   `SHA256SUMS`, signs it and each archive, and publishes them as the GitHub Release of the tag
   ([Checksums and signatures](#checksums-and-signatures)): a draft first, whose files are downloaded again and
   checked, then the Release. A version with a pre-release suffix (`-alpha`) is marked as a pre-release.
   Its notes are the version's section of `CHANGELOG.md` (step 5). GitHub takes 125 000 characters of notes: a
   section is cut before the first entry or heading that starts past 100 000 bytes (and in any case before
   120 000), and ends with a link to the changelog at the tag. The section `[0.1.0-alpha]` is about twice that
   (212 786 bytes), so the first release's notes are cut: GitHub shows the 100 599 bytes `scripts/dist.sh notes`
   prints (100 414 characters), the cut falls inside `### Added`, after 156 of its 214 entries, and what follows it
   (`### Changed`, `### Fixed` and `### Format`) is in the changelog only. What a release must say first is at the top of its section: the
   notice of `v0.1.0-alpha` (the format is unstable, what the release is, the placeholder `persia-server`, the
   Unicode tables, and that the list is cut) comes before `### Added`, and names the format version itself.
   The job stops when a Release or a draft of the tag exists, or when it cannot ask: it asks
   `gh release view vX.Y.Z` and then the list of releases, whose drafts GitHub documents as shown to "users with push
   access" (that the job's `contents: write` token counts is an inference, not yet seen in a run; gh's own "release
   not found" also comes when gh's question about drafts failed, ROADMAP 10.5.26). If a run failed after it made the
   draft, delete the draft (`gh release delete vX.Y.Z`, which leaves the tag; never with `--cleanup-tag`, which
   deletes the tag too) before running the job again, and first list what is there:
   `gh api --paginate 'repos/tomiok/persiaDB/releases?per_page=100' --jq '.[] | {id, tag_name, draft}'` shows
   drafts to the maintainer. With immutable releases on, whether a deleted draft leaves the tag's name usable is not
   documented ([Who may make a release](#who-may-make-a-release)). Do not start the workflow by hand on a tag: it
   refuses, since that run would sign other archives as the release. Then check a download yourself
   ([Verifying a download](#verifying-a-download)), and start the `macos-install` workflow with the tag
   (`gh workflow run macos-install.yml -f tag=vX.Y.Z`): it runs
   `bash scripts/dist.sh macos-install https://github.com/tomiok/persiaDB/releases/download/vX.Y.Z` on a Mac of each
   architecture ([macOS](#macos-gatekeeper-and-the-quarantine-mark)). With a Mac at hand, run that command on it
   too. Last, start the Homebrew tap's `update` workflow with the tag
   (`gh workflow run update.yml -R tomiok/homebrew-persia -f tag=vX.Y.Z`): it writes the tap's formulae from the
   Release's `SHA256SUMS` ([Homebrew](#homebrew)). Until it has run, the tap installs the release before, and CI's
   `brew` job fails on `main` and on every pull request.
   What the first tag's run showed is in [What no dry run shows](#what-no-dry-run-shows).
8. **Publish.** From a clean checkout of the tag, with the maintainer's crates.io token:
   `cargo publish --workspace --locked --exclude persia-server --exclude persia-proto`. The server and its protocol
   crate stay off crates.io until authentication and limits land (ROADMAP 13.0.11, 13.0.12), and
   stay in the dry run so their packages keep building. Cargo publishes the crates in dependency order and waits for
   each to be available before the next. A crate that fails stops the run; fix forward with a patch release, since a
   published version cannot be replaced.
   - **What a publish needs.** A crates.io API token of the maintainer's with the scopes `publish-new` (the first
     version of a crate) and `publish-update` (every later one), given with `cargo login` or in
     `CARGO_REGISTRY_TOKEN`, and a verified email address on the crates.io account. Without a token cargo stops
     before it uploads anything; without a verified email crates.io refuses the first crate. Either way nothing is
     uploaded.
   - **Resuming after a refusal part way.** crates.io limits how many new crates an account publishes in a short time:
     past it, it answers 429 with the time to wait, and the run stops after the crates it has uploaded. Once that time
     has passed, publish only what is left, one crate at a time and in the same order, from the same checkout:
     `cargo publish --locked -p <crate>`. Running the whole command again fails before it uploads anything, naming a
     crate whose version is already in the index. `https://index.crates.io/pe/rs/persia` (one file per crate, under
     the first two and the next two letters of its name) lists the versions that are up.
   - **`v0.1.0-alpha`** (2026-12-14, by the maintainer, from a clean clone of the tag): the first try stopped for want
     of a token and the second was refused for want of a verified email, with nothing uploaded; the third published
     `persia-analysis`, `persia-format`, `persia-storage`, `persia-blob` and `persia-engine`, then met the new-crate
     limit (429); `persia` and `persia-cli` followed with `cargo publish --locked -p`. The seven crates are on
     crates.io at `0.1.0-alpha`; `persia-server` and `persia-proto` are not.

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
example `persia-v0.1.0-alpha-aarch64-apple-darwin.tar.gz`. Each holds one directory named like the archive, with the
binary, `LICENSE` and `NOTICE`. Each build job unpacks its archives and runs the binaries: `persia --version` must print
`persia X.Y.Z` and `persia-server --version` `persia-server X.Y.Z`. The `archives` job checks that the ten archives are there,
with those three files each and nothing else.

### cargo binstall

`persia-cli` and `persia-server` carry a `[package.metadata.binstall]` table (ROADMAP 10.5.5) that names, for each
target above, the archive of the Release `vX.Y.Z` of the crate's version and the binary's path inside it, so
`cargo binstall persia-cli@X.Y.Z` installs `persia` from the Release instead of building it. Like Cargo, binstall
picks a pre-release only when the version names it, so a pre-release is installed with its version written out. On a
target with no archive binstall may take the archive of a target the machine can run (Windows 11 on Arm takes the
x86_64 one), and otherwise builds from source, as `cargo install` does: the table turns off `quick-install`,
binstall's fallback to builds a third party makes. crates.io serves a version's manifest as it was published, so the
table reaches users from the first release published after it: `0.1.0-alpha` has none, and for it binstall finds no
archive under its own default names, tries `quick-install`, and then builds from source. `persia-server` is not on
crates.io yet (ROADMAP 13.0.11, 13.0.12). **`cargo binstall` checks neither the signatures nor `SHA256SUMS`**: the table has
no `signing` section. cargo-binstall 1.30 (2026-12-12) can check a Sigstore bundle against an identity and an issuer,
and older versions know minisign signatures only; a section
for the newer ones alone is ROADMAP 10.5.31. Its release notes also say that with `--only-signed` it accepts a crate
without the section when GitHub's attestation of the Release's assets verifies, which an immutable Release has;
that was not tried here. For a checked download, use
[the install script](#the-install-script) or [Verifying a download](#verifying-a-download). `cargo test -p xtask`
holds both tables to the names `scripts/dist.sh` writes, and CI's `binstall` job resolves every target against the
Release of the workspace's version and installs `persia` that way on Linux, macOS and Windows (macOS on `main` only:
a pull request leaves the macOS arm64 runner out, ROADMAP 10.5.61).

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
  built and again in the `archives` job on the binary as packaged, and fails when one asks for a glibc newer than the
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
Windows Server 2016, and later): `kernel32.dll`, `ntdll.dll`, `bcryptprimitives.dll`,
`api-ms-win-core-synch-l1-2-0.dll`, `ws2_32.dll` (Windows Sockets, added when `persia-server` started to listen
on TCP, ROADMAP 13.0.4), and `bcrypt.dll` and `advapi32.dll` (the system's random source, which the server's TLS
library reads through ring; added with the server's TLS, ROADMAP 13.0.11). The list is one for both binaries:
`persia.exe` may import any of them too.

- **Where it is set.** `scripts/dist.sh` gives rustc `-C target-feature=+crt-static` for the Windows target, through
  cargo's variable for a target's flags, for the release build only; the zstd C library follows it. CI's Windows
  tests, a contributor's build and `cargo install persia-cli` (with `--version` for a pre-release) keep Rust's
  default, the dynamic runtime. Cargo takes rustc flags from `RUSTFLAGS` and its other variables before that one, so
  the script refuses to package, for any target, while one of them is set.
- **How it is enforced.** The script lists the DLLs each `.exe` imports (`objdump -p`) on the Windows runner, before
  it archives anything, and again in the `archives` job on the `.exe` as packaged, and fails on a name outside the list
  above (`WINDOWS_DLLS`), on a delay-loaded DLL, or without a tool to read them. `scripts/dist.sh imports` is that
  check alone, reading the headers on its input. It sees what the program is linked against; a DLL a program loads
  while it runs (std loads `dbghelp.dll` to print a backtrace) is not in that table.
- **Adding a DLL.** A binary that starts to need another part of Windows fails the build until its name is in
  `WINDOWS_DLLS` and in the list above, as `ws2_32.dll`, `bcrypt.dll` and `advapi32.dll` were added for the server,
  each set named by the release dry run of the pull request that needed it. A C runtime DLL (`vcruntime140.dll`,
  `api-ms-win-crt-*.dll`) is not added while this decision stands.
- **What it costs.** The C runtime inside an `.exe` is the one of the Visual Studio the runner had on the day of the
  build (the build job's log names the image; MSVC 14.52 on 2026-12-12), and a fix to it reaches users only in a new
  release. Microsoft recommends the redistributable for that reason.
- **A start without the redistributable.** The runner has the Visual C++ runtime (`vcruntime140.dll` is in its
  System32 and in five more directories of its `PATH`), so the `--version` run there shows nothing about a machine
  without it. The Windows build job therefore runs `scripts/dist.sh bare-windows` (ROADMAP 10.5.22). It unpacks the
  two archives and runs each binary in Microsoft's Nano Server image of Windows Server 2025
  (`mcr.microsoft.com/windows/nanoserver`, pinned by digest in the script: `WINDOWS_BARE_IMAGE`), after a search of
  the container's drive for `vcruntime140*.dll` and `msvcp140*.dll`, hidden and system files included, found none.
  Beside them it runs a control, a one-line program it builds with Rust's default, the dynamic runtime: the control
  must import `vcruntime140.dll`, start on the runner, and fail in the container with `0xC0000135` (a DLL was not
  found). The release binaries import no runtime DLL, so they would start beside one too; the control is what shows
  that this Windows would not start a binary that needs it. `scripts/dist.sh bare-report` is the judgement alone,
  reading what the container printed.
- **What that run leaves out.** Nano Server is the smallest Windows, and the image is one version of it, the
  runner's (Windows Server 2025): nothing was started on Windows 10, on Windows 11 or on an older Windows Server.
  A newer image of the same Windows is a new digest and its tag in the comment beside it; Docker pulls it on every
  run (about half a minute), since the runner keeps no Windows image.

### macOS: Gatekeeper and the quarantine mark

The macOS binaries are **not signed with a Developer ID and not notarized** (ROADMAP 10.5.17 decided to document the
install paths instead; signing needs an Apple Developer Program membership, a certificate and secrets in the
repository, and is ROADMAP 10.5.25). The `aarch64` binary carries the ad hoc signature the linker gives every Apple
silicon binary, without which that architecture runs nothing; the `x86_64` one carries none. Gatekeeper's assessment
rejects both (`spctl --assess --type execute`). What decides whether a binary starts is whether Gatekeeper looks at
it: it looks at a file that carries the quarantine mark, the extended attribute `com.apple.quarantine`, which a
browser puts on what it downloads and `curl` does not.

- **With `curl`, in a terminal.** No mark, and nothing to take off. This is also what the install script does
  ([The install script](#the-install-script)). Check the download before you run it
  ([Verifying a download](#verifying-a-download)).

  ```sh
  curl --proto '=https' --tlsv1.2 -fLO https://github.com/tomiok/persiaDB/releases/download/vX.Y.Z/persia-vX.Y.Z-aarch64-apple-darwin.tar.gz
  tar -xzf persia-vX.Y.Z-aarch64-apple-darwin.tar.gz
  ./persia-vX.Y.Z-aarch64-apple-darwin/persia --version
  ```

  On an Intel Mac the archive is `persia-vX.Y.Z-x86_64-apple-darwin.tar.gz`.
- **With a browser.** The browser marks the archive, and both `tar` and the Finder (Archive Utility) pass the mark on
  to every file they unpack (measured on macOS 26.7.3; a note of Apple's developer support says `tar` does not). Take
  the mark off the archive before you unpack it:

  ```sh
  xattr -d com.apple.quarantine persia-vX.Y.Z-aarch64-apple-darwin.tar.gz
  tar -xzf persia-vX.Y.Z-aarch64-apple-darwin.tar.gz
  ```

  or off a directory that is unpacked already:

  ```sh
  xattr -dr com.apple.quarantine persia-vX.Y.Z-aarch64-apple-darwin
  ```

  Apple documents that macOS refuses to open software with the mark that is not notarized, and that System Settings
  (Privacy & Security, "Open Anyway") can allow it afterwards. Neither was tried here: see the last point.
- **With Homebrew.** `brew install tomiok/persia/persia` ([Homebrew](#homebrew)) is the first path with nothing
  added: Homebrew downloads the same archive with `curl` and moves its binary into place. What the runners showed
  (`macos-26` and `macos-26-intel`, Homebrew 7.0.21, run 50532909601 of a scratch branch on 2026-12-19, with
  formulae for the `v0.1.0-alpha` archives in a tap made on the runner): neither the archive in Homebrew's cache
  nor the installed binary carried the mark, or any other extended attribute; the installed `persia` had the
  SHA-256 of the one in the archive, so Homebrew signed nothing and changed nothing (still the linker's ad hoc
  signature on Apple silicon, still none on Intel); `spctl --assess --type execute` rejected it, as it rejects the
  archive's; and it printed its version. What they cannot show: Gatekeeper's refusal, or that there is none (the
  same runners started a copy of the installed binary that carried the mark); and a Mac without developer tools.
  Homebrew builds a formula that has no bottle "from source", and these have none: it installs them only on a Mac
  that has Xcode or the Command Line Tools (`xcode-select --install`). That is read in Homebrew's source, not run:
  every runner has Xcode.
- **What every run of the workflow checks.** The job `macos-install` runs `scripts/dist.sh macos-install` on a Mac of
  each architecture (`macos-26` and `macos-26-intel`), with nothing installed, on the archives the build jobs
  uploaded. For each binary it fetches the archive with `curl`, requires that neither the archive nor the unpacked
  binary carries the mark, and that `--version` prints the version. It then marks a copy of the archive as Safari
  marks a download and requires that `tar` passes the mark on to the binary; if a later macOS stops doing that, the
  job fails and this section is wrong. Last, each of the two `xattr` commands above must leave a binary without the
  mark that prints its version. `archives`, and so `sign` and `release`, wait for the job.
- **What no run shows.** Gatekeeper's refusal, and so that these commands lift one: GitHub's macOS runners start a
  binary that carries the mark (measured on both, with `spctl --status` reporting assessments enabled and
  `csrutil status` reporting System Integrity Protection disabled; which of their differences from a user's Mac
  lets it start was not established), so the job checks the mark, never the dialog. A Mac with a screen was not
  used, and none was at hand for the first release (the maintainer, 2026-12-13).
- **A download from a published Release.** No run of the release workflow makes one, a tag's included, since its
  job runs before `release` on the run's own archives, fetched from a directory.
  `bash scripts/dist.sh macos-install https://github.com/tomiok/persiaDB/releases/download/vX.Y.Z` runs the same
  paths against a Release's files, on a Mac. The workflow `macos-install`
  (`.github/workflows/macos-install.yml`) is that command on `macos-26` and `macos-26-intel`: it is started by hand
  with the tag of a published Release (Actions, `macos-install`, "Run workflow", or
  `gh workflow run macos-install.yml -f tag=vX.Y.Z`), checks that tag out, and publishes and signs nothing. GitHub
  starts it only once the file is on the default branch, and it needs a Release to download from. Its first run,
  49216854234 on 2026-12-14, for `v0.1.0-alpha` (ROADMAP 10.5.17), passed on both runners: each fetched the two
  macOS archives of its architecture from the Release's download address, and each binary printed its version after
  `curl` and `tar`, after `xattr -d` on a marked archive and after `xattr -dr` on its unpacked directory, with `tar`
  passing the mark on. On a Mac of your own the command shows the same on a user's machine; no Mac was used for the
  first release, and neither shows Gatekeeper's refusal.

The release workflow runs on a version tag (step 7), and as a **dry run** of the workspace's version, with no tag: on
a pull request that changes `release.yml`, `scripts/dist.sh`, `Cargo.toml`, `Cargo.lock` or `rust-toolchain.toml` (so
on every release PR, step 6), and by hand on any branch (Actions, `release`, "Run workflow"). A dry run publishes
nothing: the archives, the checksum file and the signatures, when it signs, stay with the run for 7 days.

`just dist` builds and checks the two archives of your machine's target the same way, with the same script
(`scripts/dist.sh`), under `target/dist/`. On Linux it fails, before it archives anything, on a machine whose glibc is
newer than the floor, since such a binary is not a release binary: run it in the image the workflow names to get one.

### Checksums and signatures

A release is twenty-two files (ROADMAP 10.5.4;
[ADR-0077](./adr/0077-release-checksums-and-keyless-signatures.md)): the ten archives, `SHA256SUMS`, which holds one
`<sha256>  <archive>` line for each archive, and a signature `<file>.sigstore.json` of `SHA256SUMS` and of each
archive. The first Release, `v0.1.0-alpha`, was published so on 2026-12-14 by run 49214253219 of the release
workflow, and checked from a download ([What no dry run shows](#what-no-dry-run-shows)).

- **Keyless signatures.** The signatures are made by [cosign](https://docs.sigstore.dev/) in the workflow's `sign`
  job with the identity GitHub gives that run, not with a key: there is no signing key, and no secret in the
  repository or in its settings. What a user trusts is that identity, the release workflow of this repository run on
  the release's tag:
  `https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/vX.Y.Z`, issued by
  `https://token.actions.githubusercontent.com`. A `.sigstore.json` file holds the signature, the short-lived
  certificate that names the identity, and the proof that both are in Sigstore's public transparency log.
- **What a signature says.** That the release workflow, as it is in the commit the tag points at, produced those
  bytes. It says nothing about who pushed the tag: that is decided by two settings of the repository, the rulesets for
  release tags and GitHub's immutable releases ([Who may make a release](#who-may-make-a-release)), both on since
  2026-12-14. Without them, whoever can push a tag to the repository could make a release.
- **Which runs sign.** Every signature is a permanent, public log entry that names the repository, the ref, the
  commit and the run, eleven for a run. So only these sign (`scripts/dist.sh signing`): a pushed tag; a manual run
  on a branch (on a tag it fails in the first job: GitHub would give it the tag's identity, and its archives are
  not the release's); and a pull request of this repository that changes the workflow or `scripts/dist.sh`, since
  that is a change to how releases are signed. A pull request that changes only `Cargo.toml`, `Cargo.lock` or
  `rust-toolchain.toml` (a dependency bump, a release PR) writes and checks `SHA256SUMS` and signs nothing, and a
  fork's pull request never signs. A dry run's signatures carry the identity of its own ref
  (`...release.yml@refs/pull/<n>/merge`), which is no release's: they do not verify with the command below, which
  names a tag. One limit: running the jobs of a tag's finished run again builds and signs again, as the release,
  archives whose bytes differ from the published ones (ROADMAP 10.5.18); the `release` job then stops, because the
  Release exists, and the published files stay what they were.
- **What every signing run checks** (`scripts/dist.sh verify-release`): the directory holds the twenty-two files
  and nothing else, each archive matches `SHA256SUMS`, each of the eleven signatures verifies with the command
  below for the run's identity, and a copy of each archive with one byte changed fails both its checksum and its
  signature, as a changed `SHA256SUMS` fails its signature. Every run, signing or not, checks the checksum half
  (`scripts/dist.sh verify-checksums`).
- **Who may publish.** The workflow's token only reads, in every job but two. `sign` has `id-token: write`, the
  identity; `release` has `contents: write` and runs on a pushed tag only. It creates the Release as a draft with
  the twenty-two files, downloads them again, compares them with what it uploaded, runs the checks above on the
  download, and only then publishes. It stops before the draft when a Release or a draft of the tag exists. Both
  jobs run GitHub's own actions (checkout and the download of artifacts; `sign` also their upload) and the script;
  cosign is a download the script checks against a SHA-256 (cosign 3.1.6). `cargo test -p xtask` holds the
  workflow to this: the two jobs are compared with their expected text line for line, and no other job may have
  permissions of its own.

### Who may make a release

A signature says which workflow produced the files, not who pushed the tag. Two settings of the repository decide
that, and what can be done to a release once it is published (ROADMAP 10.5.23;
[ADR-0077](./adr/0077-release-checksums-and-keyless-signatures.md), the amendment of 2026-12-13). They are settings,
not files: only the maintainer can change them, no command, script or workflow of this repository does, and nothing in
the repository can hold them to anything. `cargo xtask release-settings` (`just release-settings`) reads them from
GitHub's API and prints them; with `--check` it fails unless they are the ones decided here. It only reads, and it
needs the maintainer's `gh`: GitHub returns a ruleset's bypass list, and answers the question about immutable
releases at all, only to a token with admin access to the repository. (GitHub's REST reference also documents a 404
for a repository with the setting off; on 2026-12-13 the API answered 200 with `enabled: false`, the `off` below.)

- **The decision** (the maintainer's, 2026-12-13).
  1. **Only the maintainer creates a release tag.** A tag ruleset on `refs/tags/v*` with the rule "Restrict
     creations" (`creation`) and the repository's admin role alone on its bypass list. The pattern is every tag that
     starts with `v` (`*` does not cross a `/`): wider than the two patterns the workflow runs on. A workflow's
     token, an app or a deploy key with write access cannot create such a tag.
  2. **Nobody moves or deletes one.** A second tag ruleset on the same pattern with "Restrict updates" (`update`),
     "Restrict deletions" (`deletion`) and "Block force pushes" (`non_fast_forward`), and an empty bypass list, so
     it holds the maintainer too. It is a second ruleset because a bypass list belongs to a ruleset, not to a rule;
     GitHub applies the rules of every ruleset that matches a ref.
  3. **A published Release is immutable.** GitHub's immutable releases, on: once a Release is published, no file of
     it can be added, replaced or deleted, and its tag cannot be moved, or deleted while the Release exists. Its
     title, its notes and its pre-release mark stay editable. A draft is not held, and the order of the `release`
     job (a draft with every file, a download, the checks, then the publication) is the one GitHub recommends with
     this setting.
- **The settings as they are**, as `cargo xtask release-settings` printed them:
  - 2026-12-13, before any tag: `immutable releases: off` and `tag rulesets: none`: not applied yet.
  - 2026-12-14, the day `v0.1.0-alpha` was made: the maintainer applied the decision at 04:26 UTC with the commands
    below, and `cargo xtask release-settings --check` printed this before the scratch tag, after it was taken away,
    and again at 05:35 UTC, after the release:

    ```text
    tomiok/persiaDB, as GitHub's API answers:
    immutable releases: on
    tag ruleset 29450440 "release tags: no move, no delete": active, on refs/tags/v*; rules: deletion, non_fast_forward, update; bypass: nobody; the caller: never
    tag ruleset 29450439 "release tags: who may create": active, on refs/tags/v*; rules: creation; bypass: RepositoryRole 5 (always); the caller: always
    as decided (docs/releasing.md, "Who may make a release")
    ```

    GitHub's answers of that day, verbatim, are a test of the check (`xtask/src/release_settings.rs`), which prints
    these lines from them.
- **Applying them**, once, with `gh` logged in as the maintainer:

  ```sh
  gh api --method POST repos/tomiok/persiaDB/rulesets --input - <<'JSON'
  {
    "name": "release tags: who may create",
    "target": "tag",
    "enforcement": "active",
    "bypass_actors": [{ "actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always" }],
    "conditions": { "ref_name": { "include": ["refs/tags/v*"], "exclude": [] } },
    "rules": [{ "type": "creation" }]
  }
  JSON
  gh api --method POST repos/tomiok/persiaDB/rulesets --input - <<'JSON'
  {
    "name": "release tags: no move, no delete",
    "target": "tag",
    "enforcement": "active",
    "bypass_actors": [],
    "conditions": { "ref_name": { "include": ["refs/tags/v*"], "exclude": [] } },
    "rules": [{ "type": "update" }, { "type": "deletion" }, { "type": "non_fast_forward" }]
  }
  JSON
  gh api --method PUT repos/tomiok/persiaDB/immutable-releases
  cargo xtask release-settings --check
  ```

  The block is indented with its list item: copy it from the rendered page, or without the two leading spaces, since
  each here-document ends only at a line that is exactly `JSON`.
  Each `POST` answers with the ruleset and its `id`; the `PUT` answers nothing (204). In the web interface the same
  is: Settings, Rules, Rulesets, "New ruleset", "New tag ruleset", the status set to "Active" (a new ruleset is
  "Disabled"), the pattern `v*` under "Target tags", and under "Tag protections" either "Restrict creations" alone,
  with the repository admin role added under "Bypass list", or "Restrict updates", "Restrict deletions" and "Block
  force pushes" with nobody on the list ("Restrict deletions" and "Block force pushes" are ticked on a new ruleset:
  untick them in the first). Immutable releases are Settings, the section "Releases", "Enable release immutability".
  Whichever way, `--check` is what says the result is the decision. `5` is the id of the admin role: GitHub's REST
  reference does not print the number, so the check also reads what GitHub says of the caller
  (`current_user_can_bypass`), which must be `always` for the first ruleset and `never` for the second.
- **A scratch tag first.** Before the first release tag, a tag that matches `v*` and neither of the workflow's
  patterns shows the two rulesets at work and starts nothing:

  ```sh
  git tag vprobe && git push origin vprobe                 # accepted: the admin role bypasses "Restrict creations"
  git tag -f vprobe HEAD~1 && git push -f origin vprobe    # must be refused
  git push origin :refs/tags/vprobe                        # must be refused
  ```

  On 2026-12-14, before the first release tag (rule-suites 5794898047, 5794899960 and 5794900652): the creation was
  judged `bypass`, its rule `creation` failing and the admin role bypassing it, while the second ruleset's three
  rules passed; the move was refused (`GH013`, "Cannot update this protected ref." and "Cannot force-push to this
  tag": `update` and `non_fast_forward` failed), and so was the deletion (`GH013`, "Cannot delete this tag":
  `deletion` failed). It was taken away as written below, the deletion with the second ruleset off judged `pass`
  (rule-suite 5794904904), and it started no workflow.

  To take it away again, switch the second ruleset off (its page, the status "Disabled", "Save changes"), run the
  last command, delete the local tag (`git tag -d vprobe`), switch the ruleset back to "Active", and run `--check`.
  `gh api "repos/tomiok/persiaDB/rulesets/rule-suites?ref=refs/tags/vprobe"` lists how GitHub judged each of the
  pushes (`pass`, `fail` or `bypass`).
- **Redoing a tag.** Before its Release is published, a release tag on the wrong commit can be deleted only that
  way: the second ruleset switched off on purpose, and on again afterwards. Once the Release is published, nothing
  redoes it: deleting an immutable Release does not free its tag's name, so a bad release is fixed with the next
  version (step 8 says the same of a crate).
- **What the settings do not do.** They hold every other account, app, key and token; they do not hold the
  maintainer's own account, which can edit, switch off or delete a ruleset and turn immutable releases off (a
  Release published while they were on stays immutable). Immutable releases do nothing for a tag before its Release
  is published: from the push of the tag to the last step of the `release` job, the rulesets alone hold it. And
  neither setting stops the jobs of a tag's finished run from being run again (Checksums and signatures, above).
- **What GitHub's documentation leaves open** (read 2026-12-13), and what the scratch tag and the first tag showed
  (2026-12-14):
  - that the admin role covers the owner of a repository of a personal account, and that its id is 5: **shown.**
    GitHub answers the maintainer `RepositoryRole` 5 on the first ruleset with `current_user_can_bypass: always`, and
    the pushes that created `vprobe` and `v0.1.0-alpha` were judged `bypass`, their rule `creation` failing
    (rule-suites 5794898047 and 5795121890);
  - that the second ruleset lets through the push that creates a tag (creation and update are separate rules):
    **shown.** In the same two rule-suites, `update`, `deletion` and `non_fast_forward` passed;
  - that making a draft of a Release for a tag that exists, and publishing it, is not a creation or an update of
    the tag for the workflow's token, which is on no bypass list: **shown.** The `release` job of run 49214253219
    made the draft, checked it and published it; the tag still points where it was pushed (tag object `7dc86072`,
    commit `143d1ad7`), and GitHub's rule-suites of that day list no push to the tag but the one that created it;
  - that a draft deleted after a failed run (step 7) leaves the tag's name usable while immutable releases are on:
    **still unproven.** No run failed and no draft was deleted. GitHub says the protection starts when a Release is
    published, and says nothing of a deleted draft. If the second run's publication is refused, release the next
    version;
  - that immutable releases can be turned on for a public repository of a personal account on the free plan:
    **shown for this repository.** The `PUT` was accepted, GitHub answers `"enabled":true`, and the Release of
    `v0.1.0-alpha` is immutable. The account's plan was not read: GitHub's API returned none to the maintainer's
    token;
  - that GitHub answers an admin with `"bypass_actors": []` for the second ruleset, and does not leave the key out
    as it does for an outsider: **shown.** It did, `--check` passed with no change, and the check is now tested on
    GitHub's own answers of that day as well as on answers written by hand.

### Verifying a download

In a directory with the files of a release (for one archive: the archive, its `.sigstore.json`, `SHA256SUMS` and
`SHA256SUMS.sigstore.json`):

1. **The checksum.** Linux: `sha256sum --check --ignore-missing SHA256SUMS`. macOS:
   `shasum -a 256 --check --ignore-missing SHA256SUMS` (the option needs the `shasum` of Perl 5.28 or newer;
   with an older one, check the archive's own line: `grep <archive> SHA256SUMS | shasum -a 256 --check`). Each
   archive present must be reported `OK`. Windows
   (PowerShell): `(Get-FileHash <archive> -Algorithm SHA256).Hash` is the first field of the archive's line in
   `SHA256SUMS`, in upper case.
2. **The signature**, with [cosign](https://docs.sigstore.dev/cosign/system_config/installation/) 3.1.3 or newer,
   for `SHA256SUMS` (which then vouches for every archive that passed step 1) or for an archive itself:

   ```sh
   cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
     --certificate-identity https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/vX.Y.Z \
     --certificate-oidc-issuer https://token.actions.githubusercontent.com
   ```

   with the release's tag in place of `vX.Y.Z`. It prints `Verified OK`. Give the identity whole, never a pattern
   that matches the repository alone: a dry run of a pull request also signs as this repository's workflow, on
   another ref.

A checksum alone shows that a download is complete; only the signature shows where it came from.

### The install script

On Linux and macOS, `scripts/install.sh` (POSIX `sh`, ROADMAP 10.5.7) installs `persia` from a Release. A user
fetches it from `main` and reads it before running it:

```sh
curl --proto '=https' --tlsv1.2 -fsSLO https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.sh
sh install.sh [--version X.Y.Z] [--to <dir>] [--no-signature]
```

It picks the archive of the machine (`uname -s`, `uname -m`: the four Linux and macOS targets above; on any other
machine, Linux with musl included, it installs nothing and exits non-zero), downloads it with `SHA256SUMS` and
`SHA256SUMS.sigstore.json` from the Release of `--version` (default: the newest Release the API lists, a pre-release
included), checks the signature of `SHA256SUMS` with the command of [Verifying a download](#verifying-a-download),
then the archive against its line, before anything is unpacked, runs the binary's `--version`, and moves it into
`--to` (default: `$PERSIA_INSTALL_DIR`, or `~/.local/bin`). Without cosign, with a cosign older than the 3.1.3 this
page asks for, or with one whose version it cannot read, it stops before any download, unless `--no-signature` (or
`PERSIA_NO_SIGNATURE=1`) says to go on with the checksum alone. A failed check installs nothing. The script is served
from `main`, not from a Release, so it is neither in `SHA256SUMS` nor signed: reading it is the check (ROADMAP 10.5.30
attaches it to each Release).

On Windows, `scripts/install.ps1` (ROADMAP 10.5.7) does the same with the `.zip` of `x86_64-pc-windows-msvc`, in
Windows PowerShell 5.1 or PowerShell 7, fetched and read the same way:

```powershell
Invoke-WebRequest -UseBasicParsing -OutFile install.ps1 https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 [-Version X.Y.Z] [-To <dir>] [-NoSignature]
```

It reads the architecture from `PROCESSOR_ARCHITEW6432`, else `PROCESSOR_ARCHITECTURE` (on 64-bit Arm or 32-bit
x86, which have no archive, and on a system that is not Windows, it installs nothing and exits non-zero; a
PowerShell that runs as x86_64 under emulation on 64-bit Arm reads `AMD64` and installs the x86_64 build, which runs
under the same emulation), runs the same checks in the same order with the same cosign command and minimum
(`-NoSignature`, or `PERSIA_NO_SIGNATURE=1`, goes on with the checksum alone), and puts `persia.exe` into `-To`
(default: `$env:PERSIA_INSTALL_DIR`, or `~\.local\bin`). It does not change the PATH: it says when the directory is
not on it. `-ExecutionPolicy Bypass` applies to that one run, where the machine's policy would refuse a downloaded
script. Where Windows PowerShell 5.1 offers no TLS 1.2 by default (an older .NET), run
`[Net.ServicePointManager]::SecurityProtocol = 'Tls12'` before the `Invoke-WebRequest` above: GitHub refuses older
versions (the script asks for TLS 1.2 itself). CI's `install` job runs `install.sh` against the newest Release on
Linux (with the pinned cosign of `scripts/dist.sh`) and on macOS (`--no-signature`; on `main` only, as a pull
request leaves the macOS arm64 runner out, ROADMAP 10.5.61), and `install.ps1` on Windows, in
Windows PowerShell 5.1, with cosign of the same version, pinned in the job: twice, the second time over the binary
the first installed, and with `-Version` (the script's reading of the list of releases, which it asks for without
one, runs there on the job's own answer). `scripts/powershell.sh` lints `install.ps1` with PSScriptAnalyzer
(`just lint`), and the tests of `cargo test -p xtask` run both scripts with stand-ins for the downloads and for
cosign.

### Homebrew

`brew install tomiok/persia/persia` installs `persia` from the tap
[`tomiok/homebrew-persia`](https://github.com/tomiok/homebrew-persia) (ROADMAP 10.5.6, 10.5.48, 10.5.49;
[ADR-0077](./adr/0077-release-checksums-and-keyless-signatures.md), the two amendments of 2026-12-19), on macOS (Apple
silicon and Intel) and on Linux (x86_64 and 64-bit Arm). The formula downloads the release archive of the machine,
the file the install script installs, checks it against the `sha256` it holds for it, and puts the binary into
Homebrew's `bin`; it builds nothing and has no dependency. The tap holds the Release its `update` workflow was last
run for: the newest, a pre-release included, once step 7 of the checklist is done. It also has a formula for
`persia-server`. The one written for `v0.1.0-alpha` says that its binary is a placeholder, which that release's is;
`scripts/tap.sh` no longer writes that description (ROADMAP 13.0.4), so the next Release's formula describes the
server, and a run of `update` for `v0.1.0-alpha` would now write the new description for the old binary.

- **Trust.** Since Homebrew 6.0.0 a tap that is not Homebrew's own is loaded only once the user trusts it. The
  full name `tomiok/persia/persia` taps the repository and trusts that one formula; in a terminal Homebrew 7.0.21
  asks for a confirmation first (read in its source, `trust.rb`: 7.0.19 and 7.0.20 have no such prompt and trust
  without asking, 7.0.17 was not read; a runner has no terminal, and is not asked). After that install the short
  name works for that formula with nothing more (`brew info`, `brew reinstall`, `brew upgrade`, `brew test`). A
  formula that is trusted neither itself nor through its tap is refused, by `brew install`, `brew info`,
  `brew fetch` and `brew audit` alike: `persia-server` after that install, and `brew install persia` in a tap that
  is tapped and not trusted. `brew trust tomiok/persia` trusts the tap, and so both formulae;
  `brew trust --formula tomiok/persia/persia` trusts the one. Neither taps the repository (for `--formula`, read in
  Homebrew 7.0.21's source, not run: the probe trusted the formula after `brew tap`): with the tap trusted and
  never tapped, `brew install persia` finds no formula of that name, and after `brew tap tomiok/persia` it
  installs. All but the confirmation, and `brew trust --formula` without the tap, was seen on the runners. With
  Homebrew 7.0.17 and 7.0.21, in a tap made on the runner (`brew tap-new`): the full name trusting the one
  formula, the refusals of `brew info` and `brew audit`, the short name refused in a tapped, untrusted tap, and
  `brew trust` of the tap. With 7.0.21 only, against the tap itself: the full name tapping the repository (the
  `brew` jobs of CI run 50550363041), and, in scratch run 50553049431 on `macos-26` and `ubuntu-latest`, the
  short name after the full-name install and after each trust, `persia-server` refused after that install (also
  by `brew fetch`), and the tap trusted and never tapped.
- **What a formula holds.** For macOS and for Linux (`on_macos`, `on_linux`), and in each for 64-bit Arm and x86_64
  (`on_arm`, `on_intel`), the address of that target's archive and its `sha256`; `bin.install` of the binary; and a
  test that requires `<binary> <version>` of `<binary> --version`. It has no `version` line: Homebrew reads the
  version from the archive's address (`0.1.0-alpha` from `v0.1.0-alpha`), and `brew audit` refuses a line that
  repeats it. Homebrew does not run on Windows, so the `.zip` is in no formula.
- **Where the `sha256` come from.** `scripts/tap.sh` writes both formulae:

  ```sh
  bash scripts/tap.sh <tag> <tap directory> [--no-signature]
  ```

  It downloads `SHA256SUMS` and `SHA256SUMS.sigstore.json` of the Release of `<tag>`, checks the signature with the
  command of [Verifying a download](#verifying-a-download), as the install script does (the same lines; cosign
  3.1.3 or newer, and `--no-signature` goes on without the check), reads the line of each of the eight archives,
  and writes `Formula/persia.rb` and `Formula/persia-server.rb` into the directory. A signature that does not
  verify, or a file that does not hold exactly one line for each archive, writes nothing. It downloads no archive:
  a formula's `sha256` is a line of the signed `SHA256SUMS`, and Homebrew checks its own download against it.
  Homebrew itself checks no signature. `cargo test -p xtask` (`xtask/src/repo_checks/tap.rs`) runs the script with
  stand-ins for `curl`, cosign and `mv`, and holds what it writes for the `SHA256SUMS` of `v0.1.0-alpha` byte for byte.
- **How the tap is updated.** By the tap's own workflow, `update` (`.github/workflows/update.yml` of the tap),
  started by hand with the tag of the Release (step 7):
  `gh workflow run update.yml -R tomiok/homebrew-persia -f tag=vX.Y.Z`. It checks out this repository at its input
  `ref` (by default `main`), installs the cosign `scripts/dist.sh` pins, runs `scripts/tap.sh`, and, when the
  formulae differ from the tap's, commits them and pushes the commit with the run's own token, which reaches the
  tap alone. With any other value of `ref`, a run started on the tap's `main` prints what the formulae would
  change and commits nothing (ROADMAP 10.5.48, the tap's commit `35039f8`): a change of the script can so be run
  from its pull request's branch first. The workflow compares the input with the word `main`, so
  `refs/heads/main` or a commit of `main` is another value too (read in the workflow). Started on another branch
  of the tap (`gh workflow run --ref`), such a run commits there (read in the workflow, not run). That dry run is a test in the workflow's last step, made after the
  ref's script has run, and no run on GitHub has reached it: it holds for a script that is trusted. Before that
  commit a run with another `ref` committed what its script wrote, and the one such run (10.5.6) left the tap as
  it was only because the script wrote the formulae the tap held. The script runs in the job that holds the tap's
  token, in the same checkout as the step that commits, so it is trusted as much as that token is. There is no
  secret, in either repository: the
  release workflow does not write to the tap, since its token reaches this repository only and a credential for
  the tap would be this repository's first secret. So `release.yml` and `scripts/dist.sh` are as they were, and the
  change signed nothing. The release workflow starting the update itself is ROADMAP 10.5.46.
- **What a user of the tap trusts.** The tap's repository: a formula is Ruby that Homebrew runs, and whoever can
  push to the tap decides what it installs. That is the maintainer's account and the tap's own workflow. Past its
  first commit, the tap changes through that workflow or by the maintainer's hand.
- **What CI runs.** The `brew` job, on `macos-26`, `macos-26-intel`, `ubuntu-latest` and `ubuntu-24.04-arm` (a pull
  request leaves `macos-26` out, ROADMAP 10.5.61), with the Homebrew of the runner's image: `brew install tomiok/persia/persia` from the tap as it is, the installed
  `persia` must print the version of the newest Release, and after `brew trust tomiok/persia` both formulae must
  pass `brew audit --strict --online`. `brew style tomiok/persia` runs on the three other runners and not on the
  Intel Mac, where Homebrew has no bottle of shellcheck and builds it from source (a probe's job there ran into its
  30-minute limit and lost its log; in the next probe, run 50532909601, `brew style` was still building cmake for
  shellcheck when the probe stopped it after 10 minutes). Between a release and the tap's update the job fails, on
  purpose: it is what says that step 7 is not finished. The job installs `persia` only; of `persia-server` it
  downloads the runner's archive with `brew fetch tomiok/persia/persia-server`, which fails when the formula's
  `sha256` is not the archive's (ROADMAP 10.5.49: with every `sha256` of that formula changed, the command ended
  with `reports different checksum` in scratch run 50560492596 on `macos-26` and `ubuntu-latest`; by Homebrew's source,
  read and not run with a changed sum, `brew audit` asks only whether the address answers). It runs the Homebrew
  of the runner's image, unpinned, and `brew audit` installs Homebrew's gems from rubygems.org in every run: a
  failure with the tap at the newest Release's version is Homebrew's or the runner's, not the pull request's, but
  for one: `brew fetch` ending with `reports different checksum`, when a rerun ends the same, is a `sha256` of the
  tap's `persia-server.rb` that is not its archive's, and the tap's to fix. Read the job's log and rerun it; when
  a new audit or style rule refuses a formula, change `scripts/tap.sh`, merge that
  change with this job still failing (it reads the tap, which no pull request moves), and then run the tap's
  workflow again, with the newest Release's tag and the default `ref`. The Intel Mac is a Tier 3 configuration of
  Homebrew, whose log says that GitHub drops its Intel runners in 2027: that runner leaves the matrix when it
  goes.
- **What no run shows.** The workflow's commit: the tap's first formulae were written with the script and pushed by
  hand, so both runs for `v0.1.0-alpha` found nothing to commit, and the step that pushes with the run's token runs
  for the first time at the next release (ROADMAP 10.5.47; its lines were run against a local repository, with the
  push pointed at a local bare repository and no token, where they committed and pushed once and then found
  nothing to commit). The workflow's dry run for another `ref`: its lines were run against a local repository
  only. On GitHub the one run with another `ref` (10.5.6) was of the workflow before that dry run was added, and the
  one run since (run 50560411251) named the default `ref`; both found the tap's formulae unchanged. The
  confirmation in a terminal. An upgrade from one Release to the next:
  `brew upgrade persia` was run only with the tap at the installed version, where it found the formula and
  answered `already installed`. A Mac without the Command Line Tools, and Gatekeeper
  ([macOS](#macos-gatekeeper-and-the-quarantine-mark), "With Homebrew"). A Linux where Homebrew finds neither a
  `clang` nor a `gcc`: the line of its source that refuses a formula without a bottle on such a Mac is not the
  Mac's alone (read, not run: the runners have both). And a Linux older
  than the runners': on a glibc before 2.39 Homebrew first installs a glibc and a gcc of its own for any formula
  (twelve bottles for a formula with no dependency, on AlmaLinux 8 with another project's archive), and the
  binary still runs against the system's glibc, whose floor is the one above (2.28).

### What no dry run shows

A dry run on a branch shows, on that run's own files: the ten archives, `SHA256SUMS` matching them, the eleven
signatures verifying with the command above for the run's identity, and one changed byte failing both. It cannot show
what happens on a tag. Until the first tag these were written and never run; `v0.1.0-alpha` (ROADMAP 10.5.2), an
annotated tag on `143d1ad7` (the merge commit of PR #186), pushed alone at 04:43 UTC on 2026-12-14 after `main`'s CI
had passed on that commit, showed them:

- **The `release` job as a whole** (ROADMAP 10.5.4): run 49214253219 of the release workflow, its eleven jobs
  passed. The `release` job, with its `contents: write` token, found no Release and no draft, created the draft with
  the twenty-two files, downloaded them again, compared them with the upload, checked them, and published the Release
  at 04:50:18 UTC.
- **The identity `...release.yml@refs/tags/vX.Y.Z` in a certificate**: the run's own check verified the eleven
  signatures as `https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v0.1.0-alpha`, and so did
  the documented command on a download of the published files (the fourth point).
- **The notes as GitHub shows them, and the pre-release mark**: the Release is marked a pre-release, and its notes
  are, byte for byte, the 100 599 bytes `scripts/dist.sh notes` prints from the section at the tag (100 414
  characters): the notice first, then 156 of the 214 **Added** entries, and last the line that links the changelog at
  the tag.
- **A download from the published Release**, checked twice. The maintainer's check: after
  `gh release download v0.1.0-alpha`, `sha256sum --check --ignore-missing SHA256SUMS` reported each of the ten
  archives `OK` (cosign was not installed on that machine). The signatures were checked by Claude Code, an AI
  assistant, not by the maintainer: on a download of the twenty-two files, with the pinned cosign 3.1.6, the
  documented command printed `Verified OK` for `SHA256SUMS` and for each of the ten archives, an archive with one byte
  changed was refused, and the Linux x86_64 `persia` printed `persia 0.1.0-alpha`; later the same day, on a new
  download, `scripts/dist.sh verify-release` passed for the tag's identity (every archive with one byte changed
  failing both its checksum and its signature).
- **The macOS install paths on a Release's own files** (ROADMAP 10.5.17): run 49216854234 of the `macos-install`
  workflow, started by hand with `v0.1.0-alpha` (on `143d1ad7`), ran
  `bash scripts/dist.sh macos-install https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha` on
  `macos-26` and `macos-26-intel`, and both jobs passed. No Mac was used
  ([macOS](#macos-gatekeeper-and-the-quarantine-mark)).
- **The `release` job under the two tag rulesets and immutable releases** (ROADMAP 10.5.23): applied at 04:26 UTC,
  before the tag; the job published with both on, and the Release is immutable. What the scratch tag and the first tag
  showed of what GitHub's documentation leaves open is in [Who may make a release](#who-may-make-a-release).

Still unshown: a failed run's draft deleted and the `release` job run again on the same tag (whether the tag's name
stays usable, [Who may make a release](#who-may-make-a-release)); Gatekeeper's refusal, and a download checked on a
Mac or on Windows (the checks of a download above were made with `sha256sum` and the Linux cosign); and the list of
releases that `publish` asks for (ROADMAP 10.5.26) holding a draft for the `release` job's token, which GitHub
documents for "users with push access" and no run has shown.

`cargo test -p xtask` runs `sign`, `verify-release` and `publish` on a tag with stand-ins for `cosign` and `gh`. That
shows what the script does with their answers: the order of the five `gh` calls and their arguments (for the
workspace's version and, on a copy of the script in a tree of its own, for `0.1.0-alpha`, each with `--prerelease`
when the version has a `-`), and that an existing draft, a signature that does not verify, a changed file that does,
and a draft that differs from the upload each stop it before anything is published. It shows nothing of what the real
`gh` and GitHub do: the first tag's run is what showed that.

Known limits of these archives, each a ROADMAP leaf: there is no static musl archive for Linux (10.5.21); the macOS
binaries are not signed with a Developer ID or notarized (10.5.25); and two runs do not produce the same bytes
(10.5.18).
