//! The nightly's slow suites run the whole workspace (ROADMAP 15.2.59). `cargo test` stops after the first test
//! binary that fails unless it is told `--no-fail-fast`: from 2026-12-07 one failing test in persia-engine's `segment`
//! binary kept every binary after it, every doctest and seven crates out of the nightly for sixteen nights.

use super::dist::jobs;
use super::guides::read;

#[test]
fn the_nightly_slow_tests_run_every_test_binary_whatever_fails() {
    let nightly = read(".github/workflows/nightly.yml");
    let all = jobs(&nightly);
    let (_, lines) = all
        .iter()
        .find(|(job, _)| *job == "slow-tests")
        .expect("nightly.yml: the job `slow-tests`");
    let runs: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.trim().strip_prefix("- run: "))
        .collect();
    assert_eq!(
        runs,
        ["cargo test --workspace --features slow --release --no-fail-fast"],
        "nightly.yml: the slow-tests job's commands"
    );
    // A test step written another way (`run:` under a `name:`, a block) must not stop at its first failure either.
    for line in lines.iter().filter(|l| l.contains("cargo test")) {
        assert!(
            line.contains("--no-fail-fast"),
            "nightly.yml: a slow-tests `cargo test` without `--no-fail-fast`: {line}"
        );
    }
}
