//! Which CI jobs take a macOS arm64 runner on a pull request (ROADMAP 10.5.61). From 2026-12-21 GitHub's hosted
//! macOS arm64 runners took one of a CI run's four arm64 jobs and left the others waiting until GitHub cancelled them,
//! unstarted, after about 15 minutes ("The job was not acquired by Runner of type hosted even after multiple
//! attempts"), so every run failed. On a pull request only `test` runs there now: `install` and `binstall` (on
//! `macos-latest`) and `brew` (on `macos-26`) leave that runner out with a matrix `exclude:` that names it on a
//! `pull_request` event and names no runner on any other, so a push to `main` and a run by hand still take every
//! runner. `brew` keeps the Intel Mac (`macos-26-intel`) on a pull request.

use super::dist::jobs;
use super::guides::read;

/// The `exclude:` entry that leaves `runner` out on a pull request and names no runner on another event.
fn pull_request_only(runner: &str) -> String {
    format!("- os: ${{{{ github.event_name == 'pull_request' && '{runner}' || '' }}}}")
}

/// The code lines of `ci.yml`'s job `name`, trimmed.
fn job_lines<'a>(all: &[(&str, Vec<&'a str>)], name: &str) -> Vec<&'a str> {
    all.iter().find(|(job, _)| *job == name).map_or_else(
        || panic!("ci.yml: the job `{name}`"),
        |(_, lines)| lines.iter().map(|l| l.trim()).collect(),
    )
}

#[test]
fn only_the_test_job_takes_a_macos_arm64_runner_on_a_pull_request() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    for (name, matrix, runner) in [
        (
            "install",
            "os: [ubuntu-latest, macos-latest, windows-latest]",
            "macos-latest",
        ),
        (
            "binstall",
            "os: [ubuntu-latest, macos-latest, windows-latest]",
            "macos-latest",
        ),
        (
            "brew",
            "os: [macos-26, macos-26-intel, ubuntu-latest, ubuntu-24.04-arm]",
            "macos-26",
        ),
    ] {
        let lines = job_lines(&all, name);
        assert!(
            lines.contains(&matrix),
            "ci.yml: the {name} job's matrix is not `{matrix}`"
        );
        let excludes: Vec<usize> = (0..lines.len())
            .filter(|&at| lines[at] == "exclude:")
            .collect();
        assert_eq!(
            excludes.len(),
            1,
            "ci.yml: the {name} job has no `exclude:`, or more than one"
        );
        let entries: Vec<&str> = lines[excludes[0] + 1..]
            .iter()
            .copied()
            .take_while(|l| l.starts_with("- os:"))
            .collect();
        assert_eq!(
            entries,
            [pull_request_only(runner).as_str()],
            "ci.yml: the {name} job's `exclude:` is not the pull-request-only `{runner}`"
        );
        assert!(
            !lines.contains(&"include:"),
            "ci.yml: the {name} job has an `include:`"
        );
    }
    // `test` keeps the macOS arm64 runner on every event.
    let test = job_lines(&all, "test");
    assert!(
        test.contains(&"os: [ubuntu-latest, macos-latest]"),
        "ci.yml: the test job's matrix is not `os: [ubuntu-latest, macos-latest]`"
    );
    assert!(
        !test.iter().any(|l| *l == "exclude:" || *l == "include:"),
        "ci.yml: the test job leaves a runner out or adds one"
    );
}
