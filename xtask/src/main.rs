//! Repo tooling for Persia DB, run as `cargo xtask <command>` (alias in `.cargo/config.toml`).
//!
//! Written in Rust so the only tool a contributor needs is the pinned toolchain.
#![forbid(unsafe_code)]

mod check_deps;
mod fences;
mod fixtures;
mod github_setup;
mod miri_filters;
mod progress;
mod proto;
mod public_api;
mod release_settings;
mod repo_checks;
mod test_hooks;
mod unicode_tables;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};

const USAGE: &str = "usage: cargo xtask <command>

commands:
  check-deps   enforce crate dependency rules (CLAUDE.md \"Architecture\", \"Dependencies\")
  progress     regenerate PROGRESS.md from ROADMAP.md [--record [--date YYYY-MM-DD] | --check]
  fixtures     write the current format version's golden fixtures in crates/persia-format/tests/fixtures/format/ [--check]
  proto        regenerate crates/persia-proto/src/gen/ from persia.proto (protox, tonic-prost-build; no protoc) [--check]
  miri-filters check that `just miri`'s test filters and --skips match the tests they name
  test-hooks   check that `just test` and CI's test job name every persia-engine suite gated on `test-hooks`
  unicode-tables check that persia-analysis does not compile with a unicode-segmentation or unicode-normalization at
               another Unicode version than its tables are pinned to (probe builds under target/unicode-tables/)
  public-api   write crates/persia/public-api.txt, persia's public API from rustdoc JSON (dated nightly), and check
               that every listed item has a doctest [--check]
  github-setup create/update GitHub labels and milestones [--repo OWNER/NAME] [--apply]
  release-settings print the tag rulesets and the immutable-releases setting as GitHub's API answers (read-only);
               with --check, fail unless they are the ones docs/releasing.md decides [--repo OWNER/NAME] [--check]";

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Returns whether the command passed.
fn run() -> Result<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("check-deps") => check_deps::run(&repo_root()?),
        Some("progress") => progress::run(&repo_root()?, rest),
        Some("fixtures") => fixtures::run(&repo_root()?, rest),
        Some("proto") => proto::run(&repo_root()?, rest),
        Some("miri-filters") => miri_filters::run(&repo_root()?),
        Some("test-hooks") => test_hooks::run(&repo_root()?),
        Some("unicode-tables") => unicode_tables::run(&repo_root()?),
        Some("public-api") => public_api::run(&repo_root()?, rest),
        Some("github-setup") => github_setup::run(&repo_root()?, rest),
        Some("release-settings") => release_settings::run(rest),
        _ => {
            eprintln!("{USAGE}");
            Ok(false)
        }
    }
}

/// The repository root: the parent of this crate's directory.
fn repo_root() -> Result<PathBuf> {
    let xtask_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    xtask_dir
        .parent()
        .map(PathBuf::from)
        .context("xtask must live one level below the repository root")
}
