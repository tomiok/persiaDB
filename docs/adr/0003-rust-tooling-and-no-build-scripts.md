# ADR-0003: Repo tooling in Rust (`xtask`), and no build scripts

- Status: accepted
- Date: 2026-10-09
- Related: ADR-0001 (amends its enforcement details), CLAUDE.md "Dependencies"; ROADMAP 0.5, 11.1.3–11.1.4, 10.5.24,
  10.5.6; ADR-0077

## Context

Repo tooling (dependency-rule checks, progress graph, GitHub setup) started as Python scripts. That added a second
runtime for contributors and CI, and the project owner asked to avoid Python. Separately, gRPC code generation is
usually done in a `build.rs` with `prost-build`/`tonic-build`, which needs a `protoc` binary at build time. Every
user would then need `protoc` to compile Persia, which breaks the zero-friction pillar, and build scripts run
arbitrary code on every build.

## Decision

1. Repo tooling lives in the `xtask` workspace crate, run as `cargo xtask <command>` (alias in `.cargo/config.toml`).
   The pinned Rust toolchain is the only requirement. No Python or other runtimes in the repo.
2. A fourth dependency tier, **repo tooling only**: `toml`, allowed only in `xtask`. `xtask` is a binary, so it may
   also use the binary-only crates (`anyhow`, ...). Enforced by `cargo xtask check-deps` (`TOOLING_ONLY`, `BINARIES`).
   This replaces ADR-0001's references to `scripts/check_deps.py`.
3. **No `build.rs` anywhere** (also enforced by `cargo xtask check-deps`). Generated code, such as the gRPC stubs in
   `persia-proto`, is produced by an xtask command, committed, and CI regenerates it and fails on any diff
   (ROADMAP 11.1.4). Data tables use `const fn` or `include_bytes!`.
   The rule covers the workspace's own crates. Allowed third-party dependencies (ADR-0001) may have build
   scripts (e.g. `crc32c` probes the compiler version) as long as building still needs only the pinned toolchain.

## Consequences

- One language and one toolchain for code and tooling; tooling is tested with `cargo test` like everything else.
- Building Persia never needs `protoc` or any other external tool.
- Generated code is reviewed in PRs and versioned with the `.proto` files.
- Regenerating proto code is an explicit step (`cargo xtask proto`), and CI catches anyone who forgets it.

## Alternatives considered

- **Keep Python tooling:** working and already tested, but a second runtime the owner did not want.
- **Bash scripts:** fine for small glue, fragile for the ROADMAP parser and graph renderer.
- **`build.rs` codegen with a vendored `protoc`:** avoids the install step, but still runs codegen on every build
  and hides the generated API from review.

## Amendment (2026-12-13, ROADMAP 10.5.24): shellcheck and actionlint, as pinned downloads

`scripts/dist.sh` (ADR-0076's amendment for ROADMAP 10.5.3, item 8) is bash that no tool read, and nothing parsed the
workflows' expressions and job conditions but GitHub, on a run. Decided by the maintainer (2026-12-13):

1. **`scripts/lint.sh` lints both**, in CI's lint job and in `just lint` (so in `just check`): shellcheck on
   `scripts/*.sh`, and actionlint on `.github/workflows/`, which also gives each `run:` block it takes for bash or
   sh to shellcheck, less seven codes it always leaves out (SC1091, SC2194, SC2050, SC2153, SC2154, SC2157, SC2043).
   It takes a block for PowerShell, and gives it to nothing, in a job whose `runs-on` is a `windows-*` label and
   that names no `shell: bash` (`ci.yml`'s `test-windows`); a job on `${{ matrix.os }}` is read as bash on every
   leg, whatever shell a leg runs it in, so a step written for a Windows leg there names `shell: bash`
   (`release.yml`'s `bare-windows` step does; the one step of `build` without a shell, `rustup toolchain install`,
   is the same line in bash and in PowerShell). A finding of any severity fails. The two findings shellcheck had
   (`ls` read for file names, in `scripts/dist.sh`) were fixed, not suppressed; actionlint had none.
2. **Both tools are downloads the script pins**, by version and by the SHA-256 of the archive of each of four
   machines (Linux and macOS, `x86_64` and 64-bit Arm), kept under `target/tools/`: shellcheck 0.12.0 and actionlint
   1.7.12. Not the runner image's shellcheck, which changes with the image (0.11.0 on `ubuntu-latest`, 0.9.0 on
   `ubuntu-24.04` and in Ubuntu 24.04's packages, on the day of the decision), and no image has actionlint; a finding
   should not depend on which machine looked. This is the second exception to decision 1's "the pinned Rust
   toolchain is the only requirement": `just check` now needs `curl` and, the first time, the network. Nothing is
   installed outside the repository's `target/`, and no crate is added.
3. **A script, not an xtask command**, as `scripts/dist.sh` is: it downloads two programs and runs them, and xtask
   has neither an HTTP client nor SHA-256. `cargo test -p xtask` (`xtask/src/repo_checks/lint.rs`) holds the pins to
   their form and CI and the justfile to the script, and runs the script with stand-ins for `curl` and for the two
   tools.
4. **A green lint is checked to mean something.** Every run ends by adding a finding to a copy of each script and
   to a workflow of its own, and fails unless shellcheck and actionlint fail on them, actionlint on an expression
   and on a `run:` line both: actionlint drops its shellcheck rule without a word when it cannot run shellcheck.

Moving a pin is a change of the version, of the four SHA-256 of its archives (GitHub's API gives each asset's digest;
actionlint also publishes `actionlint_<version>_checksums.txt`) and, when the new version reports more, of the code it
reports on. Scripts outside `scripts/` (`benches/compare/datasets/fetch.sh`, the measurement scripts kept under
`docs/perf/data/`) are not linted.

## Amendment (2026-12-14, ROADMAP 10.5.7): PowerShell and PSScriptAnalyzer, as pinned downloads

`scripts/install.ps1`, the install script for Windows, is PowerShell, which neither tool above reads, and its tests
need a PowerShell to run it in, which a Linux or macOS machine does not have. Decided by the maintainer (2026-12-14):

1. **`scripts/powershell.sh` lints `scripts/*.ps1`** with PSScriptAnalyzer, every rule of its default set, in CI's
   lint job and in `just lint` (so in `just check`): a finding of any severity fails, and every run ends by adding
   an `Invoke-Expression` to a copy of each script and failing unless the analyzer reports it.
2. **PowerShell and the analyzer are downloads the script pins**, as decision 2 of the amendment above pins its
   tools: PowerShell 7.7.1, by the SHA-256 of the archive of each of the four machines, and PSScriptAnalyzer 1.25.0,
   by the SHA-256 of its package (the `.nupkg` of its release, the bytes the PowerShell Gallery serves), kept under
   `target/tools/`, checked again on every run and unpacked once for each pair of pins. Not the runner image's
   PowerShell and analyzer, which change with the image (PowerShell 7.6.10 and PSScriptAnalyzer 1.25.0 on the day of
   the decision), and which a developer's machine may not have. This is the third exception to decision 1's "the
   pinned Rust toolchain is the only requirement" (its downloads are some 75 MB of PowerShell for the machine and
   15 MB of PSScriptAnalyzer, unpacked into some 460 MB); nothing is installed outside the repository's `target/`,
   and no crate is added.
3. **The tests of `install.ps1` run it in that PowerShell** (`scripts/powershell.sh tool` prints its path): the tests
   of `cargo test -p xtask` (`xtask/src/repo_checks/install_ps1.rs`) download it the first time, skip with a message
   where it cannot be had (offline), and fail there in CI. They pack their stand-in archives with `zip`, which keeps
   the mode that lets a stand-in binary run on Linux and macOS.
4. **A script, not an xtask command**, for decision 3's reason above. `xtask/src/repo_checks/powershell.rs` holds the
   pins to their form and CI and the justfile to the script.

## Amendment (2026-12-19, ROADMAP 10.5.6): `scripts/tap.sh`, which another repository's workflow runs

`scripts/tap.sh` writes the two formulae of the Homebrew tap `tomiok/homebrew-persia` from the `SHA256SUMS` of a
Release, after checking that file's signature (ADR-0077's amendment of the same day for ROADMAP 10.5.6). The maintainer decided
(2026-12-19) a script that checks the signature as `scripts/install.sh` does, with an amendment here and a repo
check that runs it with stand-ins and holds its output for `v0.1.0-alpha`. As built:

1. **A script, not an xtask command.** It runs in the tap's own workflow, on a checkout of this repository in which
   nothing is built: an xtask command would compile xtask there, and with it `persia-format` and its zstd C
   library, on every update. It downloads two files with `curl` and runs cosign, and xtask has neither an HTTP
   client nor a cosign, decision 3's reason of the amendment of 2026-12-13.
2. **It pins no tool.** It uses the cosign on the PATH, as `scripts/install.sh` does, with the same floor (3.1.3);
   the tap's workflow gives it the cosign `scripts/dist.sh` pins (`cosign-install`). Nothing is downloaded into
   `target/tools/`, `just check` needs nothing it did not need, and no crate is added: this is not a further
   exception to decision 1's "the pinned Rust toolchain is the only requirement".
3. **It is read and run like its siblings.** shellcheck reads it (`scripts/lint.sh` reads every `scripts/*.sh`), and
   `cargo test -p xtask` (`xtask/src/repo_checks/tap.rs`) holds its targets and binaries to `scripts/dist.sh`, its
   signature check to the lines of `scripts/install.sh`, and runs it with stand-ins for `curl`, cosign and `mv`.
4. **The formulae are not files of this repository**, so the rule for generated files (produced by `cargo xtask`,
   committed, CI fails when regenerating changes them) does not reach them: they are committed in the tap, by the
   tap's workflow, and the first ones by hand, as the script wrote them (no run of the workflow has committed yet,
   ROADMAP 10.5.47). What stands for that rule here is the text the test holds, byte for byte, for the `SHA256SUMS` of
   `v0.1.0-alpha`, which is what the tap holds, and CI's `brew` job, which installs from the tap as it is.

## Amendment (2026-12-24, ROADMAP 13.0.2, 13.0.3): `cargo xtask proto` generates the server protocol's code

ADR-0079 records the server protocol's code generation; this amendment records how it fits the decisions above.

1. **Generated code, as decision 3 says.** `cargo xtask proto` writes `crates/persia-proto/src/gen/persia.v1.rs`
   from `crates/persia-proto/proto/persia/v1/persia.proto`, and the file is committed. `persia-proto` has no
   `build.rs`; it includes the file with `include!`, so `cargo fmt` never rewrites it.
2. **No new requirement.** protox parses the `.proto` file in Rust and tonic-prost-build writes the code, both
   tooling-only dependencies of `xtask` (`TOOLING_ONLY` in `xtask/src/check_deps.rs`), like `toml`. No contributor
   and no CI job needs `protoc`: decision 1's "the pinned Rust toolchain is the only requirement" holds, and this is
   not an exception to it. The cost is about twenty crates that `xtask` compiles the first time any `cargo xtask`
   command runs.
3. **CI fails when regenerating changes the file.** `cargo xtask proto --check` regenerates into a scratch directory
   under `target/` and compares bytes; the unit test `committed_proto_is_current` runs the same comparison in
   `cargo test --workspace` (CI's test job), and `just repo-checks` runs the command. No workflow changed.
