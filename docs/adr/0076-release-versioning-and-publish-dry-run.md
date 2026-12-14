# ADR-0076: One release version for every crate, exact internal pins, `publish = true` and a `cargo publish --dry-run` job

- Status: proposed
- Date: 2026-12-12
- Related: SPEC §15; ROADMAP 10.1.42, 10.1.53, 10.1.55, 10.5.1, 10.5.2, 10.5.3, 10.5.8, 10.5.10, 10.5.12, 10.5.14,
  10.5.15, 10.5.16, 10.5.17, 10.5.22, 10.5.25; ADR-0003, ADR-0018, ADR-0063, ADR-0075, ADR-0077

## Context

ROADMAP 10.5.1 asks for versioning, a changelog and `cargo publish --dry-run` in CI before the first release
(10.5.2). The workspace was `publish = false`, version `0.0.0`, and its internal dependencies were path-only. Trying
the dry run on that tree (2026-12-12, cargo 1.99.0) showed:

- `cargo publish --dry-run` refuses a crate whose `publish` is `false` before it packages anything.
- `cargo package` packages such a crate, but a crate that depends on another member (all but `persia-format`,
  `persia-analysis` and `persia-proto`) fails: "all dependencies must have a version requirement specified when
  packaging", and with a version, "no matching package named `persia-format` found" on crates.io. Cargo resolves the
  members of one packaging run against each other only when they can be published.
- With `publish = true` and versions beside the paths, all nine crates package. `persia`'s dev-dependency on itself,
  which turns on `test-hooks` and `async` for its tests, then fails the same way: with a version it has to resolve on
  crates.io, where `persia` is not yet.

So a real dry run needs the flag flipped. The maintainer chose that (2026-12-12) over a partial job that would build
three packages and only list the files of the other six. CLAUDE.md asks for the MSRV ADR before any `publish = false`
is flipped: ADR-0075 lands first, in the same change set.

The crate names `persia`, `persia-format`, `persia-storage`, `persia-analysis`, `persia-engine`, `persia-blob`,
`persia-proto`, `persia-server` and `persia-cli` were all free on crates.io that day.

## Decision

1. **`publish = true` in `[workspace.package]`.** Every member that inherits it (`publish.workspace = true`) is
   published: `persia-format`, `persia-storage`, `persia-analysis`, `persia-engine`, `persia-blob`, `persia`,
   `persia-proto`, `persia-server` and `persia-cli`. The four that are never published keep `publish = false` in their
   own manifests (`xtask`, `persia-testutil`, `persia-engine-tests`, `persia-docs`), as ROADMAP 10.1.53 set them up
   to. Nothing is published by this: no crates.io token is in the repository or in CI, and publishing is a step of the
   release checklist (`docs/releasing.md`) that the maintainer runs.
2. **One release version.** Every published crate has the workspace's `version` (`version.workspace = true`), and
   they are released together. `docs/stability.md` says which of them carries the stable API (`persia`); the others
   are its building blocks.
3. **Exact internal pins.** Each internal entry of `[workspace.dependencies]` that names a published member carries
   `version = "=X.Y.Z"`, the workspace's version: a user who depends on `persia` X.Y.Z gets exactly the engine it was
   tested with, and `persia`'s use of hidden engine items (ADR-0063) cannot meet another engine release. `persia-testutil`
   stays path-only (never published; `cargo package` strips a path-only dev-dependency). `persia`'s dev-dependency on
   itself is `{ path = "." }`, not `workspace = true`, for the same reason; `cargo xtask check-deps` allows exactly
   that spelling for a crate's dev-dependency on itself. A release bumps the version in `[workspace.package]` and the
   pins together; `cargo test -p xtask` fails when they differ.
4. **What crates.io requires.** Each published crate has a `description` of its own and inherits `license`,
   `repository` (and `homepage`) from the workspace; `persia` has keywords and categories. Cargo only warns on a
   missing description and crates.io refuses the upload, so `cargo test -p xtask` checks it.
5. **The dry run.** CI's `publish-dry-run` job runs `just publish-dry-run`, `cargo publish --dry-run --workspace
   --locked`: it packages the nine crates, resolves them against each other, builds each package (libraries and
   binaries) and uploads nothing. It catches a file a package needs and does not ship, a dependency without a
   version, and a package that does not build on its own, before a release.
6. **The changelog.** `CHANGELOG.md` keeps the Keep a Changelog form it has: `## [Unreleased]` first, then one
   `## [X.Y.Z] - YYYY-MM-DD` section per release, newest first, each with a link reference, its `### ` subsections
   each once and in the order the file's closing comment gives. `[Unreleased]` may repeat a subsection while it
   collects entries; the release merges them. Once the workspace's version is not `0.0.0`, it must have its section.
   `cargo test -p xtask` checks all of that. The steps are in `docs/releasing.md`.

## Consequences

- A `cargo publish` run by someone with a crates.io token would now publish. The release checklist is the only path
  that should; the first one is ROADMAP 10.5.2.
- The website's status text (`website/src/status.mjs`) no longer reads "unpublished" from the flag: it counts the
  crates as published only with `publish = true` and a version other than `0.0.0`. The guides and the README say
  "not published (version `0.0.0`)" instead of `publish = false`.
- The dry run builds the packages, not their tests. `persia`'s integration tests that need `internal`, `test-hooks`
  or `async` (34 suites: `persia::internal`, the maintenance hooks, `AsyncDb`) were not all gated on them: 30 did
  not build from its package, since the dev-dependency that turns those features on is stripped (the other four
  were already gated on `async`). ROADMAP 10.5.14 gated them on their features, and `just package-tests` runs
  `cargo test` in the package: see the amendment below.
- The exact pins mean a user cannot mix releases of the building blocks; that is the intent. `fst` and
  `unicode-normalization` keep their own exact pins (ADR-0075).
- `persia-server` and `persia-proto` are placeholders until M11 (the server binary exits with an error; since ROADMAP
  10.5.3 it answers `--version`, see the amendment below). They are in the dry run so their packages stay valid, and
  the release checklist (`docs/releasing.md`, step 8) leaves them out of `cargo publish` until M11.

## Amendment (2026-12-12, ROADMAP 10.5.3): prebuilt binaries

The release also builds archives of the two binaries, `persia` (the `persia-cli` crate) and `persia-server`
(`.github/workflows/release.yml`, `scripts/dist.sh`, `docs/releasing.md` "Prebuilt binaries").

1. **A runner of each target, no cross-compilation.** `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
   `x86_64-apple-darwin`, `aarch64-apple-darwin` and `x86_64-pc-windows-msvc` are each built on a GitHub-hosted runner
   of that target, named by its version (never `-latest`), with the pinned toolchain and `--locked`: the script runs
   every binary it packages, unpacked from its archive, and compares its `--version` line with the version.
2. **Names.** One archive per binary and target, `<binary>-v<version>-<target>.tar.gz` (`.zip` for Windows), holding
   one directory of that name with the binary, `LICENSE` and `NOTICE`. It is a form `cargo binstall` finds
   by default for a crate named like its binary (`persia-server`); `persia-cli` will name it in its metadata (ROADMAP
   10.5.5).
3. **The tag is the version.** On a tag the workflow fails before it builds anything unless the tag is `v` + the
   workspace's version (item 2 of the decision: one release version).
4. **A dry run, and nothing published.** Without a tag the workflow is a dry run of the workspace's version: on a
   pull request that changes the workflow, the script, `Cargo.toml`, `Cargo.lock` or `rust-toolchain.toml`, and on a
   manual run. Tag or dry run, its token only reads (`contents: read`, no job asks for more), it uses no secret, and
   the archives are artifacts of the run. That was the rule until ROADMAP 10.5.4: ADR-0077 adds the checksum file, the
   signatures and the GitHub Release, gives two jobs one permission more each, and replaces the rule
   (`xtask/src/repo_checks/dist.rs`).
5. **No build cache.** A release is built from the checkout and the registry alone.
6. **Linux archives are glibc builds**, and there is no musl archive. They were built on `ubuntu-24.04` itself and
   needed glibc 2.34, which the build job only printed; ROADMAP 10.5.15 declared a floor and moved the build into a
   container of it: see the amendment below.
7. **`persia-server --version` answers** (`-V` too), std only, while the server is a placeholder: the workflow needs
   a line to compare, and every other invocation still fails with "not implemented (M11)" (ROADMAP 0.6.4).
8. **A bash script, not an xtask command.** The packaging is `scripts/dist.sh`, an exception to ADR-0003's "repo
   tooling lives in xtask": tar and 7z write the archives either way, a release runner then builds nothing but the
   two binaries, and xtask is not built on Windows in CI. `cargo test -p xtask` runs the script's pure commands and
   its refusals, and holds its targets and binaries to the workflow's matrix and to the two crates.
9. **What the archives do not promise yet**, each a ROADMAP leaf: a declared glibc floor or musl archives (10.5.15, see the amendment below; musl is 10.5.21),
   the Windows C runtime (10.5.16, see the amendment below), macOS signing and notarization (10.5.17, see the
   amendment below; signing itself is now 10.5.25), reproducible bytes (10.5.18).

## Amendment (2026-12-12, ROADMAP 10.5.14): `persia`'s tests build and pass from its package

`cargo package` strips `persia`'s dev-dependency on itself (decision 3), so in the package no feature is on, and
`cargo test` there did not build: 30 integration targets, one unit test, 16 doctests and the `search` bench used
items that exist only with `internal`, `test-hooks` or `async`.

1. **Each one is gated on the features it needs**, in place. A suite carries one crate-level gate after its header:
   `#![cfg(feature = "internal")]` (21 suites: `persia::internal`), `#![cfg(feature = "test-hooks")]` (8: the
   maintenance, clock, backup and refresh hooks), `#![cfg(all(feature = "async", feature = "test-hooks"))]` (4: the
   async API driven through the pool's hooks) or `#![cfg(feature = "async")]` (1); 11 suites need none. A gate lives
   in the target's file, never in a module under `tests/support/`. The unit test of `options.rs` that sets the hooks
   is `#[cfg(feature = "test-hooks")]`. The 18 doctests of `src/internal/` open with a pair of `cfg_attr` doc
   attributes, so they run with `internal` and read as `ignore` without it (the two `compile_fail` ones passed in the
   package only because the module is private there). The `search` bench has `required-features = ["test-hooks"]`.
2. **The workspace still runs every suite.** The dev-dependency on itself turns `test-hooks` (and with it
   `internal`) and `async` on, so `cargo test -p persia` lists the same 548 tests as before the gates (70 unit tests,
   315 in the 45 suites, 163 doctests). `cargo test -p xtask` (`repo_checks/gates.rs`) fails when a file of
   `crates/persia` or a target's `required-features` names a feature that dev-dependency leaves off, since such a suite
   would compile to nothing and still pass; `slow` is the one feature a command line turns on instead.
3. **`just package-tests`, and CI's `package-tests` job.** The recipe packages `persia` and the five crates it is
   built from as committed (`--allow-dirty` packages the working tree), unpacks them under `target/package/tests/`
   (cargo looks for no workspace above a `target/package` directory, so a target directory inside the repository
   must be named `target`), and resolves the siblings through a `[patch.crates-io]` file passed with `--config`,
   since none is on crates.io. It removes the siblings' `source` and `checksum` lines from the unpacked `Cargo.lock`,
   so `--locked` holds every other crate to the version the package ships, and extracts with `tar -m`, because
   `cargo package` gives every file one fixed time and cargo would take an older build for a fresh one. Then it runs
   `cargo test` with no feature (238 tests pass, 18 doctests ignored), and `cargo check --all-targets` with each
   other set of features `[features]` allows without `slow` (`async`, `internal`, `async,internal`, `test-hooks`,
   `test-hooks,async`): a gate that leaves out a feature its suite needs fails with exactly the gate's features on.
   The xtask check holds that list to `[features]`. The `publish-dry-run` job and recipe are unchanged.
4. **What stays out.** From the package the gated suites are type-checked, not run (run once by hand with
   `--features test-hooks,async`: 548 passed). The other eight packages' tests are not run from their packages.

Rejected: `required-features` on 34 `[[test]]` entries (a list in the manifest that a new suite must join, and a
skipped target says nothing); moving the suites to a never-published crate as 10.1.55 did for the engine's relax
suites (34 files and their support modules, and it fixes neither the unit test, the doctests nor the bench);
excluding the suites from the package; unpacking into a temporary directory (no build is reused between runs).

## Amendment (2026-12-12, ROADMAP 10.5.15): the glibc floor of the Linux archives

The Linux binaries of 10.5.3 were built on the `ubuntu-24.04` runners and needed glibc 2.34, a number the build only
printed. Measured for this amendment on `x86_64` (both binaries, built as `scripts/dist.sh` builds them, in
containers on one machine; nothing was built for `aarch64` before the workflow's own dry run):

| Built in a userland with glibc | The binary needs | Why |
|---|---|---|
| 2.39 (Ubuntu 24.04, the runner) or 2.35 (Ubuntu 22.04) | 2.34 | `pthread_create`, `dlsym` and the other symbols glibc 2.34 moved into `libc` |
| 2.31 (Ubuntu 20.04) | 2.30 | a weak `gettid` |
| 2.28 (AlmaLinux 8, manylinux_2_28) | 2.28 | a weak `statx` |
| 2.17 (CentOS 7, manylinux2014) | 2.16 | |

The userland the build links against sets the number, not Rust (whose own floor is 2.17). A weak reference counts:
the binary built against 2.31 did not start on Debian 10 (glibc 2.28) or Ubuntu 18.04 (2.27), though its only
references newer than 2.17 were weak, and the binary built against 2.28 did not start on 2.17, 2.26 or 2.27. The 2.34
of the runner is not stable either: a program that spawns a process references `pidfd_spawnp` at `GLIBC_2.39` when
built there (seen in `xtask` and `cargo-deny`), which neither binary does yet.

1. **The floor is glibc 2.28** (maintainer's decision, 2026-12-12): `GLIBC_FLOOR` in `scripts/dist.sh`, stated in
   `docs/releasing.md`. It is the glibc of the RHEL 8 family, supported until 2029, which 2.34 leaves out; 2.17 would
   add only distributions past their end of support.
2. **The Linux targets are built in a container of that glibc**: the job's `container:` is pypa's
   `quay.io/pypa/manylinux_2_28_<arch>` (AlmaLinux 8, with gcc for the zstd C library), pinned by digest, on the
   runner of the target. It is still a native build on a machine of the target (item 1 of the first amendment). The
   build cannot ask for more than the floor, and the `--version` run of each binary happens on the floor. A job
   container cannot go lower: the runner's Node 24, which runs the JavaScript actions inside it, needs glibc 2.28.
3. **rustup comes from a pinned, checksummed `rustup-init`.** The image has none; the job downloads the version the
   workflow names (`RUSTUP_VERSION`) for its target and checks its SHA-256 before running it. The toolchain is then
   the pinned one, as everywhere.
4. **The script enforces it.** `scripts/dist.sh glibc` reads `objdump -T` text and fails when the newest `GLIBC_`
   version referenced, weakly or not, is newer than the floor, or when there is none; `package` runs it on each Linux
   binary it builds and `verify` on each as packaged, and both fail without `objdump`. `cargo test -p xtask` feeds
   the command symbol tables (the [T] of 10.5.15 without a second build) and holds the floor, the images and
   `docs/releasing.md` to each other.
5. **No musl archive yet** (maintainer's decision, 2026-12-12). A musl build of both binaries was static and started
   on glibc 2.17 to 2.43, Alpine, `busybox` and distroless `base`, where the glibc binaries do not start. In
   `persia bench` (200 000 documents, 5 000 queries, two sets of interleaved rounds) it was slower: indexing 11 % to
   14 %, the median phrase query 57 % to 69 %, the median term query 3 % to 11 %; the cause was not profiled. It
   needs a musl C compiler on the runner and a second rustup target, so the "no cross-compilation" rule would have
   to admit it. ROADMAP 10.5.21 decides it with the server's image (11.5.1).

Rejected: declaring 2.34 and building on the runner (leaves out the RHEL 8 family, and the number moves with the
runner image and with what std links); the `ubuntu-22.04` runners (the same 2.34, and the label is retired on
2027-04-17); `almalinux:8` with `dnf install gcc` (a package install that is not pinned, in the release build);
glibc 2.17 through a `docker run` step in manylinux2014 (an end-of-life base for distributions past their end of
support); cargo-zigbuild (a cross-compiling tool, and `zig cc` as the C compiler and the linker of the released
binaries only); musl as the only Linux archives (every Linux user would get the slower binary).

## Amendment (2026-12-12, ROADMAP 10.5.16): the C runtime of the Windows archives

The Windows binaries of 10.5.3 linked the C runtime dynamically, Rust's default for `x86_64-pc-windows-msvc`. Read
from the archives of the dry run of 2026-12-12 (`objdump -p`; linker 14.52, build 37029, on the `windows-2025`
image with Visual Studio 2026 18.12): `persia.exe` imported 132 symbols from twelve import descriptors, 37 of them
from the C runtime, which is `VCRUNTIME140.dll` (9 symbols; it comes with the Visual C++ Redistributable, not with
Windows) and six `api-ms-win-crt-*-l1-1-0.dll` (the Universal CRT, a part of Windows 10 and later). The rest were
`kernel32.dll` (under two spellings), `ntdll.dll`, `bcryptprimitives.dll` and `api-ms-win-core-synch-l1-2-0.dll`.
`persia-server.exe` imported the same DLLs without `bcryptprimitives.dll`. Neither delay-loads a DLL.

1. **The C runtime is linked statically** (maintainer's decision, 2026-12-12): `-C target-feature=+crt-static`. The
   binaries need no redistributable, and a change of the runner's Visual Studio does not reach a user's machine. The
   zstd C library follows the flag: the `cc` crate compiles with `/MT` when the target has `crt-static`.
2. **`scripts/dist.sh` sets it, for the release build only** (maintainer's decision, 2026-12-12): as
   `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS`, cargo's `target.<triple>.rustflags`. The script always passes
   `--target`, so the flag reaches the target's crates and not the build scripts. CI's Windows tests, a contributor's
   build, `cargo install` and a future `persia-ffi` DLL (ADR-0018; Microsoft advises against a static runtime in a
   DLL) keep the dynamic runtime.
3. **The script refuses rustc flags from the environment.** Cargo takes them from the first of
   `CARGO_ENCODED_RUSTFLAGS`, `RUSTFLAGS`, a target's and the build's, so a caller's variable would replace the flag
   or change another target's build without a word. `package` stops, for any target, while `RUSTFLAGS`,
   `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS` or a `CARGO_TARGET_<TRIPLE>_RUSTFLAGS` is set. The
   repository's `.cargo/config.toml` sets none (`cargo test -p xtask`).
4. **The imports are an allow-list of exact names**: `WINDOWS_DLLS` in the script, the four DLLs above, compared in
   lower case. `scripts/dist.sh imports` reads `objdump -p` text (GNU or LLVM) and fails on any other name, on a
   delay import directory that is not empty, and on text that names no DLL. `package` runs it on the Windows runner
   before it archives a binary, and `verify` on the Linux runner of the `archives` job, on the `.exe` as packaged; both
   fail without an `objdump`. A new DLL is a deliberate edit of the list and of `docs/releasing.md`; std's own
   networking (`ws2_32.dll`) will be the first.
5. **What is not shown.** The runner has the redistributable installed, so its `--version` run cannot show a start
   without it, and nothing was run on a Windows without it (ROADMAP 10.5.22; see the amendment below). The list covers the import table: a
   DLL loaded while the program runs (`dbghelp.dll`, by std, for a backtrace) is outside it.

The leaf's premise, that the compiler changes under the `windows-2025` label, is weaker than it reads: the label has
named the Visual Studio 2026 image since at least August 2026, and the move to "Visual Studio 2027" announced on
2026-11-20 was a rename that was then paused. A static runtime makes the question moot for users either way; the
runtime inside a release is the one of the build's day.

Rejected: keeping the dynamic runtime and documenting the redistributable (a machine without it shows a missing-DLL
dialog at the first run, installing it needs elevation, and the runner cannot prove the documented path);
`.cargo/config.toml` (every Windows build of the repository would change, the future DLL included, and `RUSTFLAGS`
replaces it without a word); `env:` in the workflow (`just dist` on a Windows machine would build another binary than
the release); a static `vcruntime` with a dynamic Universal CRT (linker arguments no Rust documentation covers, not
tried); shipping `vcruntime140.dll` in the archive (Microsoft limits that to licensed Visual Studio users and
recommends against it, and an archive would no longer be the binary, `LICENSE` and `NOTICE`).

## Amendment (2026-12-13, ROADMAP 10.5.22): a start on a Windows without the Visual C++ runtime

The Windows binaries import no C runtime DLL (the amendment above), and the runner that runs their `--version` has
the Visual C++ runtime, so no run showed a start on a machine without it. Measured on `windows-2025` (image
`windows-2025-vs2026`, Windows 10.0.26100.33828, Docker 29.7.2 with process isolation) on 2026-12-13, with the
archives of a dry run and, as a control, the binaries of an earlier dry run that linked the runtime dynamically:

| Where | Cost | The release binaries | The dynamic control |
|---|---|---|---|
| `mcr.microsoft.com/windows/nanoserver:ltsc2025` | pulled in 24 s, 489 MB | print the version | exit `0xC0000135` |
| `mcr.microsoft.com/windows/servercore:ltsc2025` | pulled in 327 s, 5.6 GB | print the version | exit `0xC0000135` |
| the runner, its System32 copies moved away | none | start | starts: five more directories of `PATH` hold `vcruntime140.dll` |
| the runner, copies moved and `PATH` cut to System32 | none | start | exit `0xC0000135` |

Nano Server holds no `vcruntime140*.dll` and no `msvcp140*.dll` at all (it has `ucrtbase.dll`, a part of Windows);
Server Core holds the three `_clr0400` copies of the .NET Framework and no `vcruntime140.dll`. The image of the tag
was newer (26100.34034) than the runner's Windows (26100.33828) and ran.

1. **A Nano Server container, with a control** (maintainer's decision, 2026-12-13). `scripts/dist.sh bare-windows`,
   a step of the Windows build job after `package`: it unpacks the two archives and runs each binary in the image,
   and beside them a one-line program it builds with rustc and no flag, so with the dynamic runtime.
2. **The image is pinned by digest** in the script (`WINDOWS_BARE_IMAGE`: the image index of `ltsc2025` on the day,
   its tag and Windows version in a comment), as the manylinux images of the Linux builds are. The pinned image
   (26100.34034) is newer than the runner's Windows that was measured (26100.33828), and ran; it becomes the older
   of the two, the direction Microsoft documents, once the runner's image passes it.
3. **What a passing run is** (`scripts/dist.sh bare-report`, which reads what the container printed): a search of the
   container's drive for the runtime's DLLs (`dir /a /s /b`: hidden and system files too, in the directories the
   container's user may list) found none; each binary printed `<binary> <version>` and ended with 0;
   and the control ended with `-1073741515` (`0xC0000135`, a DLL was not found) and printed nothing. Before the
   container runs, the control must import `vcruntime140.dll` and start on the runner. The exit codes are read as
   text printed by `cmd` inside the container: Git Bash would show 127 for this status (read in the source of the
   Git for Windows runtime, not measured). Before it asks for the image the script waits for Docker's engine, about
   two minutes at most, and asks Windows for its service while it does not answer: on some runners of the image the
   service (`AUTO_START`) was stopped when the job reached the step, having ended with an error (`sc query`:
   STOPPED, exit 1066, service exit 1; three rehearsals, up to 40 s into the job; one failed at the pull, and
   where `net start docker` was tried the engine answered within seconds). Why was not established.
4. **Why the control.** The binaries ask for no runtime DLL, so the loader never looks for one, and they would
   start in every environment of the table. The run is evidence only where a program that does ask for it fails;
   the control also catches a copy of the runtime the search did not see.
5. **It gates the release**: a step of `build`, which every later job needs.

What it does not show: a start on Windows 10 or 11, or on an older Windows Server; Nano Server is one small Windows
of the runner's own version.

Rejected: Server Core (five more minutes on every Windows build, dry runs included, for the same answer); moving
the DLLs away on the runner (it changes System32, three files cannot be moved, and it is right only with `PATH` cut
down as well); a check that `vcruntime140.dll` is absent, alone (on the runner it is present, and in a container
it shows nothing without a program that needs it); the job's `container:` key (Linux only); a control taken from
an older run's artifacts (they expire; rustc builds one in a second).

## Amendment (2026-12-13, ROADMAP 10.5.17): the macOS archives without a Developer ID

The macOS binaries are not signed with a Developer ID and not notarized. Measured on `macos-26` (arm64) and
`macos-26-intel`, both macOS 26.7.3 with `spctl --status` reporting assessments enabled and `csrutil status`
reporting System Integrity Protection disabled, on the archives of a dry run (2026-12-13):

- The `aarch64` binary is signed ad hoc by the linker (`flags=0x20002(adhoc,linker-signed)`); the `x86_64` one is
  not signed at all. `spctl --assess --type execute` rejects both.
- A file fetched with `curl` carries no `com.apple.quarantine` attribute, and neither does what `tar` unpacks from it.
- From an archive that carries the attribute, as a browser's download does (`0083;<time>;Safari;<id>`, and `0081`),
  both `tar -xzf` and the Finder's Archive Utility pass it on to the unpacked binary. A note of Apple's developer
  support says `tar` does not; Apple's published source of `tar` does, and the runs agree with the source.
- The runners **started the binary with the attribute** (exit 0, both values, directly and through zsh). So no run
  on a hosted runner can show Gatekeeper's refusal, or that a signature or a command lifts it. Which of the
  runner's differences from a user's Mac lets a marked binary start was not established.

1. **A documented workaround, not a signature** (maintainer's decision, 2026-12-13). `docs/releasing.md` ("macOS:
   Gatekeeper and the quarantine mark") gives the paths: `curl` and `tar`, which leave no mark; and for a browser's
   download, `xattr -d com.apple.quarantine` on the archive before it is unpacked, or `xattr -dr` on the unpacked
   directory.
2. **Every run of the workflow runs those paths**: the job `macos-install`, on a Mac of each architecture, with no
   toolchain, from the archives the build uploaded (`scripts/dist.sh macos-install`). It checks the mark, since it
   cannot see the dialog: no mark after `curl` and `tar`; the mark on the binary when a marked archive is unpacked,
   which is what the page warns of, so a macOS whose `tar` stops passing it on fails the job; no mark after each
   `xattr` command; and the `--version` line each time. `archives` waits for it, so nothing is signed or published
   while a documented path fails.
3. **The leaf stays open until the first tag** (maintainer's decision, 2026-12-13). No run of the workflow, a
   tag's included, downloads from a Release: the job runs before `release`, which waits for it, so its archives are
   the run's own, from a directory (`file://`). `scripts/dist.sh macos-install` also takes the `https://` address
   of a Release's files; that form is run by hand, on a Mac, after the first tag's Release is published
   (`docs/releasing.md`, step 7), and the leaf is ticked when it has (ROADMAP 10.5.2). Until then the repo checks
   run it against a stand-in `curl`, which shows what the script asks for and nothing of what GitHub serves.
4. **Signing is its own leaf** (ROADMAP 10.5.25). A Developer ID needs an Apple Developer Program membership, a
   certificate that only the account holder can create, and three to five secrets in the repository, where the
   release's own signatures were decided to need none (ADR-0077). A notarization ticket cannot be stapled to a bare
   binary or to a `.tar.gz`, so Gatekeeper would still ask Apple at the first start.

What it does not show: Gatekeeper refusing a marked binary and the same binary starting after the command, on a Mac
with a screen; the "Open Anyway" button of System Settings for a command-line binary; macOS 15 or older.

Rejected: signing the `x86_64` binary ad hoc so that both carry a signature (it changes nothing Gatekeeper decides,
and Intel Macs run unsigned code); a check of `spctl --assess` in the job (it rejects every binary without a
Developer ID, so it would only ever fail); taking the leaf as done on the dry run's archives (the download step of
the documented path cannot run before a Release exists).

Not decided: a job after `release` that runs the `https://` form on the two macOS runners. It would put the leaf's
"on a macOS runner" in the workflow and need no Mac at hand, but it cannot hold a publication back and would itself
be unrun until the first tag.

## Amendment (2026-12-13, ROADMAP 10.5.17, the second): a manual workflow checks a Release's macOS downloads

The amendment above left one thing undecided, a job after `release` that runs the `https://` form of
`scripts/dist.sh macos-install` on the two macOS runners, and gave the leaf's last step to a Mac. The maintainer has
no Mac at hand for the first release (2026-12-13; one may follow).

1. **A workflow of its own, started by hand**: `.github/workflows/macos-install.yml` takes the tag of a published
   Release, checks that tag out and runs `bash scripts/dist.sh macos-install` with the Release's download address
   on `macos-26` and `macos-26-intel`. It refuses a tag that is not `v` + the version of the tree it checked out,
   since the script names the archives after that version.
2. **Not a job of the release workflow.** A job after `release` there would make the pull request that adds it a
   signing run, would run in a workflow whose jobs are held to their exact text, and could not hold a publication
   back anyway. The new workflow has `contents: read` and nothing else: no identity token, no secret, no upload;
   nothing it does can be taken for a release.
3. **ROADMAP 10.5.17 is ticked by its run** for `v0.1.0-alpha`, the leaf's "on a macOS runner from a downloaded
   archive". A run of the command on a Mac, when one is at hand, shows the same on a user's machine.

What it does not show: GitHub starts a manual workflow only from a file on the default branch, and the command
needs a published Release, so the workflow cannot run before the first tag; until then the repo checks hold its
text, run its step with a stand-in for the script, and the `https://` form against a stand-in `curl`. And, as
before, no hosted runner shows Gatekeeper's refusal: that needs a Mac with a screen, which was not used.

## Amendment (2026-12-13, ROADMAP 10.5.2): the first release, `v0.1.0-alpha`

The release PR of the first release (steps 1 to 6 of `docs/releasing.md`) met questions the ADR had left to it. The
maintainer decided them (2026-12-13):

1. **The version is `0.1.0-alpha`**, as the ROADMAP names the tag, not `0.1.0-alpha.1`. SemVer orders
   `0.1.0-alpha < 0.1.0-alpha.1 < 0.1.0-beta < 0.1.0`, so a later alpha of the line can be numbered. The seven
   internal requirements are `=0.1.0-alpha`, and a user's requirement names the pre-release too
   (`persia = "=0.1.0-alpha"`): Cargo selects a pre-release only when a requirement names one.
2. **The "format unstable" notice is the top of the release's changelog section**: plain paragraphs between
   `## [0.1.0-alpha]` and `### Added`. The notes of a GitHub Release are that section, cut near 100 000 bytes, and
   the section has 212 786: a notice under **Format**, the last subsection, would not reach the Release. The repo
   check of the changelog's shape allows text before the first subsection. The notice is also in `README.md` and
   `docs/stability.md`.
3. **The release stays on Unicode 17.0.0** and says so in the notice. Rust 1.100.0 and later carry Unicode 18.0.0
   in std; the analyzers move with ROADMAP 10.5.19, which the release does not wait for. The prebuilt binaries are
   built with the pinned toolchain, 1.99.0, whose std is on 17.0.0.
4. **The `persia-server` archives ship**, and the notice calls the binary a placeholder. The release workflow builds
   both binaries, and leaving one out would change `scripts/dist.sh` and `release.yml`, which a release PR must not
   (it would make the PR a signing run). The crates `persia-server` and `persia-proto` stay off crates.io (step 8).
5. **Pages state the release as made.** `README.md`, `docs/` and the website say that `0.1.0-alpha` is on crates.io
   and give its install line, from the release PR on. Between the merge and step 8 they are ahead of the registry;
   `docs/releasing.md` and the ROADMAP leaf say what is not done yet.

Entries of the closed section that said "not released yet" were reworded (step 5 now says so), and the section's
date is the day the tag was planned for: if the tag is pushed on another day, the date is corrected first.

Not decided here: the status label "Pre-alpha" beside an alpha release (ROADMAP 10.5.27), and whether a pre-1.0 tag
freezes the format version it writes, where SPEC §15 can be read both ways (ROADMAP 10.5.28). The notice claims only
what holds either way: no release before 1.0 promises to read a file another release wrote.

## Amendment (2026-12-14, ROADMAP 10.5.2): the first release, made

`v0.1.0-alpha` was made on 2026-12-14, the date of its changelog section: the annotated tag on `143d1ad7`, the merge
commit of the PR that dated the section, pushed at 04:43 UTC; the release workflow's run 49214253219 published the
GitHub Release, marked as a pre-release, at 04:50:18 UTC (ADR-0077); and the maintainer published the seven crates
to crates.io at `0.1.0-alpha` from a clean clone of the tag. `persia-server` and `persia-proto` are not published.
The interval of item 5 above, in which the pages were ahead of the registry, is over.

The publish met what the ADR had not written down: crates.io refuses a first publish without a token that may
publish new crates and without a verified email address on the account (nothing was uploaded by those two tries),
and it limits how many new crates an account publishes in a short time, so the run that published the first five
crates stopped with a 429 and the last two were published one at a time with `cargo publish --locked -p` once the
limit had passed. `docs/releasing.md`, step 8, now says both.

## Amendment (2026-12-14, ROADMAP 10.5.17): the first run of `macos-install`

Item 3 of the second macOS amendment is met. The maintainer started `macos-install` with `v0.1.0-alpha` after its
Release was published (run 49216854234, on `143d1ad7`): on `macos-26` and `macos-26-intel` it checked the tag out and
ran `scripts/dist.sh macos-install` against `https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha`, and
both jobs passed. ROADMAP 10.5.17 is ticked. No Mac was used, so a user's machine and Gatekeeper's refusal stay
unshown; Developer ID signing stays ROADMAP 10.5.25.

## Amendment (2026-12-14, ROADMAP 10.5.27, 10.5.28): the label after an alpha, and what a pre-1.0 tag freezes

The two questions the first release left open (the amendment of 2026-12-13, "Not decided here"), decided by the
maintainer on 2026-12-14:

1. **The label is "Alpha"** (ROADMAP 10.5.27): the project's only release is an alpha, `v0.1.0-alpha`, so the README's
   generated line, the website and the docs call it one, and a repo check keeps "pre-alpha" off the pages. The
   instability is said separately: the format and the API make no promise until 1.0.
2. **A tag before 1.0 freezes the format version it writes** (ROADMAP 10.5.28): `v0.1.0-alpha` froze format 1.0. A
   later layout change never amends 1.0 in place: it sets an `incompat_flags` or `rocompat_flags` bit, or bumps
   `format_major` or the changed encoding's version, so a release that does not know the change never misreads the
   file (it refuses it, or for a `rocompat_flags` bit reads it without rewriting it), and the golden files of 1.0
   stay as they are. What 1.0 does not bring before v1.0 is the promise to keep reading: a later `0.x` release may stop
   reading a frozen layout, and then refuses it. SPEC §15, `docs/stability.md` and `cargo xtask fixtures` say this:
   for a released format version the command writes only the files its directory lacks and rewrites none, and a
   repo check holds its list of them to the format versions the changelog's released sections name. Read the other
   way (nothing freezes before 1.0), an alpha binary could misread a newer file without a word; the release's notice
   holds either way, since it promises no release before 1.0 reads another's file, but a silent misread is the
   failure the format's flags and version fields exist to prevent.
   The cost: a dependency upgrade that changes the bytes the generator writes for a frozen version (zstd's one
   compressed frame) can no longer be regenerated; the generator keeps writing the frozen bytes or the change moves
   to a new version or flag.

Neither changes the format: no version bump and no fixture changed.
