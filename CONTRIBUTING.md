# Contributing to Persia DB

Thanks for your interest! Persia DB is a database, so the bar is correctness first, then speed.

## Before you start

1. Read [`SPEC.md`](./SPEC.md) (the design) and [`CLAUDE.md`](./CLAUDE.md) (the engineering rules; they apply to
   humans too).
2. Pick a leaf from [`ROADMAP.md`](./ROADMAP.md); [`PROGRESS.md`](./PROGRESS.md) lists what is ready next.
   Each leaf is one issue and one PR.
3. If the SPEC is unclear or you want to change a decision, open an issue first. Code and SPEC must never disagree.

## Setup

```bash
# rustup reads rust-toolchain.toml and installs the pinned toolchain automatically
git clone https://github.com/tomiok/persiaDB.git && cd persiaDB
cargo test --workspace
```

Cloud-storage work needs Docker: `just dev-up` starts MinIO, fake-gcs-server and Azurite on localhost
(`docker-compose.dev.yml`, images pinned by digest), and `just dev-down` stops them. Nothing else needs Docker.

## Before opening a PR

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo xtask check-deps
cargo xtask progress --check
bash scripts/lint.sh   # when a script under scripts/ or a workflow changed
bash scripts/powershell.sh   # when a PowerShell script under scripts/ changed
bash scripts/semver.sh # cargo-semver-checks on persia's API against its release on crates.io
```

`just check` runs all of it and what CI's `lint`, `test`, `semver`, `repo-checks` and `deny` jobs run on every
pull request, but for three steps only CI runs (the analyzer fingerprints of `test`, the dev compose check of
`repo-checks`, and cargo-deny on `benches/compare`). CI alone also runs the slower `miri`, `msrv`, `publish-dry-run`
and `package-tests` jobs (`just miri`, `just msrv`, `just publish-dry-run`, `just package-tests`) and the Windows job
(`test-windows`), and the `install` and `binstall` jobs, which install the newest Release with `scripts/install.sh`
(and `scripts/install.ps1` on Windows) and the Release of the workspace's version with cargo-binstall, and the `brew`
job, which installs `persia` from the Homebrew tap and audits its formulae.
`scripts/lint.sh` runs shellcheck on `scripts/*.sh` and actionlint on `.github/workflows/`, `scripts/powershell.sh`
runs PSScriptAnalyzer on `scripts/*.ps1` (and gives the tests of `scripts/install.ps1` their PowerShell; those tests
also need `zip`, and are skipped with a message without it or without the network, except in CI), and
`scripts/semver.sh` runs cargo-semver-checks on `persia` ([docs/stability.md](./docs/stability.md#the-rust-api) says
what it checks: a pull request that breaks the API declares the break in `CHANGELOG.md`, and one whose change of
`crates/persia/public-api.txt` breaks no caller, such as a renamed parameter, adds the changed lines to
`scripts/semver-accepted.txt` instead and says why in its description). Each downloads its tools once
into `target/tools/` (the versions and SHA-256 it pins, for Linux and macOS on x86_64 and 64-bit Arm), so the first run
needs the network and `curl`; nothing has to be installed by hand. `scripts/semver.sh` needs the network on every run
(it reads crates.io's index), and so does `just check`.

- Tests ship with the change, at the right layers (unit, property, golden, fuzz; see `CLAUDE.md`).
  A bug fix starts with a failing test.
- On-disk format changes need a SPEC update, a version or flag bump, an ADR in `docs/adr/`, and a golden test.
- A change to the public API of `persia`, the server's HTTP API or the on-disk format is a major, minor or patch
  change as [`docs/stability.md`](./docs/stability.md) defines; say which in the PR and the CHANGELOG entry.
- Tick the ROADMAP leaf (`[x]`) only when the Definition of Done in `CLAUDE.md` is met, then run
  `cargo xtask progress --record`.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/): `feat(engine): ...`,
  `fix(format): ...`, `docs: ...`.
- New dependencies must be on the allowed list in `CLAUDE.md`, or be justified in the PR.

## Working with Claude Code

The repo ships its own [Claude Code](https://claude.com/claude-code) setup, so AI-assisted work follows the
same rules as everyone else:

| Asset | What it does |
|---|---|
| [`CLAUDE.md`](./CLAUDE.md) | Project rules loaded into every session (pillars, coding and testing rules, Definition of Done) |
| [`.claude/skills/implement-issue`](./.claude/skills/implement-issue/SKILL.md) | `/implement-issue <leaf>`: plan from SPEC → implement → test → review → tick ROADMAP |
| [`.claude/agents/test-writer.md`](./.claude/agents/test-writer.md) | Adds unit, property, golden, fuzz, differential and crash tests |
| [`.claude/agents/code-reviewer.md`](./.claude/agents/code-reviewer.md) | Read-only review of a diff against SPEC and CLAUDE.md |
| [`.claude/agents/integration-tester.md`](./.claude/agents/integration-tester.md) | System tests: crash loops, cloud emulators, load, relevance |

Personal settings go in `.claude/settings.local.json` (git-ignored). Claude-authored commits carry a
`Co-Authored-By` trailer and get the same human review as any other PR.

## Conduct and security

By participating you agree to the [Code of Conduct](./CODE_OF_CONDUCT.md).
Report security issues privately, as described in [`SECURITY.md`](./SECURITY.md).

## License

Contributions are licensed under the [Apache License 2.0](./LICENSE), as stated in its section 5.
