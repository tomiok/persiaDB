# ADR-0075: The MSRV after the first publish: the latest two stable releases, raised only in a minor release, tested in CI

- Status: proposed
- Date: 2026-12-12
- Related: CLAUDE.md "Toolchain"; SPEC §6.3.1, §15; ROADMAP 0.1.2.1, 10.5.1, 10.5.8, 10.5.10; ADR-0003, ADR-0025

## Context

Until now the MSRV (the `rust-version` of `[workspace.package]`, which every member inherits) has been the pinned
toolchain of `rust-toolchain.toml`, by rule: `msrv_equals_pinned_toolchain` in `xtask/src/repo_checks.rs` fails a
change that moves one without the other. The MSRV was therefore always the version CI tested, and it moved every six
weeks with the pin.

That rule is right for a repository nobody depends on, and wrong for a published crate: a user who builds `persia`
with the Rust they have would need the newest stable within weeks of its release, and a patch release of Persia could
raise their required Rust by bumping the pin. CLAUDE.md asks for this ADR before the first crates.io publish, "i.e.
before any `publish = false` is flipped"; ROADMAP 10.5.1 flips the workspace's `publish` in the same change set as this
ADR, after it.

Two more facts bear on the choice:

- **std's Unicode tables are part of analyzer output.** `persia-analysis` lowercases with `char::to_lowercase` and
  `str::to_lowercase`, which read std's tables, and a unit test fails when `char::UNICODE_VERSION` differs from
  `persia_analysis::UNICODE_VERSION` (17.0.0; SPEC §6.3.1, ADR-0025). Every toolchain a release supports has to agree
  on that version, or analysis differs by the compiler a user picked.
- **Two dependencies are pinned exactly** in `[workspace.dependencies]`: `fst = "=0.4.7"`, because
  `segment/read/fst_check.rs` re-implements that version's node parser (ROADMAP 5.4.6), and
  `unicode-normalization = "=0.1.25"`, the last release on Unicode 17.0.0. The second's comment defers to "the ADR due
  before the first crates.io publish". An exact pin in a published library makes a downstream graph that needs another
  version of the crate fail to resolve.

At this ADR's date the pinned toolchain and the MSRV are Rust 1.99.0, and the newest stable release is 1.100.1.

## Decision

1. **The MSRV is declared, not derived.** It is `rust-version` in `[workspace.package]`, inherited by every member
   (`every_member_inherits_msrv` keeps that), and `docs/stability.md` states it in the form
   ``The MSRV is **Rust X.Y.Z**``; a repository check fails when the two differ. The pinned toolchain is the
   development and CI toolchain: it may be newer than the MSRV, never older (a repository check), and bumping it
   (CLAUDE.md's six-week cadence) no longer moves the MSRV. `msrv_equals_pinned_toolchain` is replaced by those two
   checks.
2. **Which Rust a release supports.** A release builds with every stable Rust from its MSRV on, and its MSRV is never
   newer than the **second-newest** stable release on the day it is published (N = 2: the latest stable and the one
   before it, about six weeks of slack). The release checklist (`docs/releasing.md`) checks it, since a test cannot
   know today's stable. N = 2 is what the repository satisfies today (1.99.0 against 1.100.1); a larger N means
   lowering the MSRV and proving the workspace on the older toolchain first.
3. **Raising the MSRV is a minor release, never a patch.** Before 1.0 that is a `0.x` minor; after 1.0 a `1.x`
   minor. Cargo's MSRV-aware resolver (the default with resolver 3) then picks, for a user on an older Rust, the last
   release that supports it. It has an entry under **Changed** in `CHANGELOG.md`. A patch release never changes
   `rust-version`. Lowering it is allowed in any release once CI proves the lower version.
4. **CI proves the MSRV.** A job, `msrv` in `.github/workflows/ci.yml`, installs the toolchain named by
   `rust-version` and runs `just msrv`: `cargo +<msrv> check --workspace --all-targets --all-features --locked`
   always (every feature, so code behind one is checked too), and `cargo +<msrv> test --workspace --locked` when
   the MSRV differs from the pin (while they are equal, the test job already runs the suite on the MSRV, and the
   duplicate run would only spend runner time). A change that uses an
   item or a language feature newer than the MSRV fails that job. The persia-analysis unit test that compares
   `char::UNICODE_VERSION` with `persia_analysis::UNICODE_VERSION` runs in that suite, so an MSRV whose std carries
   another Unicode version fails too: the MSRV can only be lowered to a release on the same Unicode version.
5. **The exact pins stay.** `fst = "=0.4.7"` and `unicode-normalization = "=0.1.25"` are published as they are.
   Each guards a property a range cannot: the audited parser, and analyzer output defined by one Unicode version
   (ADR-0025). Moving either is a deliberate change with its audit or its analyzer versions, released in a minor
   release. The cost, a downstream graph that needs `unicode-normalization ^0.1.26` failing to resolve beside
   `persia`, is accepted and stated in `docs/stability.md`.

## Consequences

- A user on the previous stable Rust can build every release, and a patch release never asks for a newer compiler.
- The pin and the MSRV drift apart after the next pin bump, and from then on the `msrv` job runs the whole suite a
  second time on the MSRV. Raising the MSRV is a decision made in its own change, not a side effect of the pin.
- The rule that toolchain changes are reviewed for analyzer output (ADR-0025) now covers two toolchains: the pin, by
  the fingerprint test of the test job, and the MSRV, by the Unicode-version unit test of the `msrv` job.
- Open: a user who builds with a stable Rust newer than the pin gets std's tables of that Rust. When std moves to
  another Unicode version, `to_lowercase` may differ from what the pin produced, and nothing in a user's build tells
  them (the unit test runs in this repository only). ROADMAP 10.5.13 decides how a build or an open notices it.
- CLAUDE.md "Toolchain", the comments of `Cargo.toml` and `rust-toolchain.toml`, README and `docs/stability.md`
  state the new rule.
