//! The release archives of the prebuilt binaries (ROADMAP 10.5.3): `.github/workflows/release.yml` and
//! `scripts/dist.sh`, and the pinned actions of every workflow.
//!
//! - **Targets.** The script's `TARGETS` are the five the roadmap names, the workflow's build matrix has one entry
//!   for each and no other, and each entry's runner is a machine of its target, named by its version (`ubuntu-24.04`,
//!   never `ubuntu-latest`): the script runs every binary it packages, and on Linux the runner sets the glibc the
//!   binary needs. The jobs outside the matrix name their runner's version too.
//! - **Binaries and names.** The script's `BINS` are `persia` from `persia-cli` and `persia-server` from
//!   `persia-server`, each a binary its crate builds; `scripts/dist.sh names` prints the ten archives
//!   `<binary>-v<version>-<target>.tar.gz` (`.zip` on Windows) for the workspace's version; and on a tag
//!   `scripts/dist.sh version` fails unless the tag is `v` + that version. `scripts/dist.sh verify` refuses a directory
//!   that does not hold exactly those ten, or holds a file it cannot list. `docs/releasing.md` names the workflow, the
//!   name form and every target.
//! - **A dry run that publishes nothing.** The workflow runs on a version tag, on a pull request that changes the
//!   files a release is built from, and on request, and on no other event. Its only `permissions` are the top-level
//!   `contents: read`; it reads no secret and has no step that publishes. ROADMAP 10.5.4 (the GitHub Release) changes
//!   that rule here, in the same change.
//! - **Pinned actions (SPEC §17).** Every `uses:` of every workflow names a commit SHA with the release it is in a
//!   trailing comment, and a repository's actions have one pin across the workflows.

use std::collections::{BTreeMap, BTreeSet};

use super::guides::{read, root};

const WORKFLOW: &str = ".github/workflows/release.yml";
const SCRIPT: &str = "scripts/dist.sh";

/// The targets ROADMAP 10.5.3 names: Linux and macOS on `x86_64` and on 64-bit Arm, Windows on `x86_64`.
const TARGETS: [&str; 5] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
];

/// `<binary>:<package>`, as the script writes them.
const BINS: [&str; 2] = ["persia:persia-cli", "persia-server:persia-server"];

/// The files whose change is a reason to try the release build: the workflow's `pull_request` paths.
const DRY_RUN_PATHS: [&str; 5] = [
    WORKFLOW,
    SCRIPT,
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
];

fn workspace_version() -> String {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    manifest["workspace"]["package"]["version"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A line without its `#` comment (a whole-line one, or one after a space).
fn code(line: &str) -> &str {
    if line.trim_start().starts_with('#') {
        return "";
    }
    line.split_once(" #").map_or(line, |(code, _)| code)
}

/// The elements of the bash array `name=( ... )` of `script`, written one per line.
fn bash_array<'a>(script: &'a str, name: &str) -> Vec<&'a str> {
    script
        .lines()
        .skip_while(|l| *l != format!("{name}=("))
        .skip(1)
        .take_while(|l| l.trim() != ")")
        .map(|l| code(l).trim())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The `(target, runner)` pairs of a workflow's matrix: each `- target: <triple>` line with the `os: <label>` line
/// after it (an entry without one has an empty runner).
fn matrix(workflow: &str) -> Vec<(&str, &str)> {
    let mut lines = workflow.lines().map(|l| code(l).trim()).peekable();
    let mut pairs = Vec::new();
    while let Some(line) = lines.next() {
        if let Some(target) = line.strip_prefix("- target: ") {
            let os = lines
                .peek()
                .and_then(|l| l.strip_prefix("os: "))
                .unwrap_or_default();
            pairs.push((target, os));
        }
    }
    pairs
}

/// Why the runner `os` is not a machine of `target` named by its version, if it is not.
fn runner_problem(target: &str, os: &str) -> Option<String> {
    let arch = target.split('-').next().unwrap_or_default();
    let of_target = if target.ends_with("-linux-gnu") {
        os.starts_with("ubuntu-") && (arch == "aarch64") == os.ends_with("-arm")
    } else if target.ends_with("-apple-darwin") {
        os.starts_with("macos-") && (arch == "x86_64") == os.ends_with("-intel")
    } else if target.ends_with("-windows-msvc") {
        os.starts_with("windows-") && arch == "x86_64" && !os.contains("arm")
    } else {
        false
    };
    if !of_target {
        return Some(format!(
            "{target} is built on `{os}`, which is not a runner of that target"
        ));
    }
    (!versioned(os)).then(|| format!("{target} is built on `{os}`: name the runner's version"))
}

/// Whether a runner label names its image's version (`ubuntu-24.04`), not the newest one (`ubuntu-latest`).
fn versioned(os: &str) -> bool {
    !os.contains("latest") && os.bytes().any(|b| b.is_ascii_digit())
}

#[test]
fn the_script_and_the_matrix_build_the_five_targets_each_on_its_runner() {
    let script = read(SCRIPT);
    assert_eq!(bash_array(&script, "TARGETS"), TARGETS);
    let workflow = read(WORKFLOW);
    let pairs = matrix(&workflow);
    let targets: Vec<&str> = pairs.iter().map(|(t, _)| *t).collect();
    assert_eq!(targets, TARGETS, "{WORKFLOW}: the build matrix");
    let problems: Vec<String> = pairs
        .iter()
        .filter_map(|(t, os)| runner_problem(t, os))
        .collect();
    assert!(problems.is_empty(), "{WORKFLOW}: {problems:#?}");
    // The jobs outside the matrix name their runner's version too: `verify` reads the archives with that image's
    // tar, unzip and file.
    let runners: Vec<&str> = workflow
        .lines()
        .filter_map(|l| code(l).trim().strip_prefix("runs-on: "))
        .collect();
    assert!(runners.contains(&"${{ matrix.os }}"), "{runners:?}");
    for runner in runners {
        assert!(
            runner == "${{ matrix.os }}" || versioned(runner),
            "{WORKFLOW}: `runs-on: {runner}` does not name the runner's version"
        );
    }
    for command in ["version", "package", "verify"] {
        assert!(
            workflow
                .lines()
                .any(|l| code(l).contains(&format!("bash {SCRIPT} {command}"))),
            "{WORKFLOW} does not run `bash {SCRIPT} {command}`"
        );
    }
}

#[test]
fn a_runner_of_another_target_or_without_a_version_fails() {
    for (target, os) in [
        ("x86_64-unknown-linux-gnu", "ubuntu-24.04"),
        ("aarch64-unknown-linux-gnu", "ubuntu-24.04-arm"),
        ("x86_64-apple-darwin", "macos-26-intel"),
        ("aarch64-apple-darwin", "macos-26"),
        ("x86_64-pc-windows-msvc", "windows-2025"),
    ] {
        assert_eq!(runner_problem(target, os), None);
    }
    for (target, os) in [
        ("x86_64-unknown-linux-gnu", "ubuntu-latest"),
        ("x86_64-unknown-linux-gnu", "ubuntu-24.04-arm"),
        ("aarch64-unknown-linux-gnu", "ubuntu-24.04"),
        ("x86_64-apple-darwin", "macos-26"),
        ("aarch64-apple-darwin", "macos-26-intel"),
        ("aarch64-apple-darwin", "macos-latest"),
        ("x86_64-pc-windows-msvc", "windows-latest"),
        ("x86_64-pc-windows-msvc", "windows-11-arm"),
        ("x86_64-pc-windows-msvc", "ubuntu-24.04"),
        ("x86_64-unknown-linux-musl", "ubuntu-24.04"),
        ("x86_64-unknown-linux-gnu", ""),
    ] {
        assert!(runner_problem(target, os).is_some(), "{target} on {os}");
    }
    let workflow = "matrix:\n  include:\n    - target: a-b # one\n      os: x-1\n    - target: c-d\n    # - target: e-f\n";
    assert_eq!(matrix(workflow), [("a-b", "x-1"), ("c-d", "")]);
    let script = "A=(\n    one\n    # two\n    three # last\n)\nB=(\n    four\n)\n";
    assert_eq!(bash_array(script, "A"), ["one", "three"]);
    assert_eq!(bash_array(script, "B"), ["four"]);
}

/// The names of the binaries the crate `package` (in `crates/<package>`) builds.
fn binaries(package: &str) -> Vec<String> {
    let dir = format!("crates/{package}");
    let manifest: toml::Table = read(&format!("{dir}/Cargo.toml")).parse().unwrap();
    assert_eq!(manifest["package"]["name"].as_str(), Some(package));
    match manifest.get("bin").and_then(toml::Value::as_array) {
        Some(bins) => bins
            .iter()
            .map(|b| b["name"].as_str().unwrap().to_owned())
            .collect(),
        None if root().join(&dir).join("src/main.rs").exists() => vec![package.to_owned()],
        None => Vec::new(),
    }
}

#[test]
fn the_script_archives_the_binaries_the_two_crates_build() {
    let script = read(SCRIPT);
    assert_eq!(bash_array(&script, "BINS"), BINS);
    for entry in BINS {
        let (bin, package) = entry.split_once(':').unwrap();
        assert!(
            binaries(package).iter().any(|b| b == bin),
            "{package} builds no binary `{bin}`"
        );
    }
}

/// Runs `bash scripts/dist.sh <args>` as on a tag `tag`, or as a dry run without one.
#[cfg(unix)]
fn dist(args: &[&str], tag: Option<&str>) -> std::process::Output {
    let mut bash = std::process::Command::new("bash");
    bash.arg(root().join(SCRIPT)).args(args);
    bash.env_remove("GITHUB_REF_TYPE")
        .env_remove("GITHUB_REF_NAME");
    if let Some(tag) = tag {
        bash.env("GITHUB_REF_TYPE", "tag")
            .env("GITHUB_REF_NAME", tag);
    }
    bash.output().unwrap()
}

/// The script runs where its interpreter is: CI's Linux and macOS test jobs, and the release's Windows job through
/// Git Bash. The tests that run it are `cfg(unix)`: `cargo test -p xtask` on Windows skips them, with or without Git
/// Bash, and nothing else of this module.
#[cfg(unix)]
#[test]
fn the_script_names_ten_archives_by_version_and_target_and_a_tag_must_be_the_version() {
    let version = workspace_version();
    let out = dist(&["version"], None);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("{version}\n")
    );

    let mut expected = Vec::new();
    for target in TARGETS {
        for entry in BINS {
            let bin = entry.split_once(':').unwrap().0;
            let suffix = if target.contains("-windows-") {
                "zip"
            } else {
                "tar.gz"
            };
            expected.push(format!("{bin}-v{version}-{target}.{suffix}"));
        }
    }
    assert_eq!(expected.len(), 10);
    let out = dist(&["names"], None);
    assert!(out.status.success(), "{out:?}");
    let names = String::from_utf8(out.stdout).unwrap();
    assert_eq!(names.lines().collect::<Vec<_>>(), expected);

    // On the tag of this version every command goes on; on any other tag none does, before anything is built.
    let tag = format!("v{version}");
    for command in ["version", "names"] {
        assert!(dist(&[command], Some(&tag)).status.success(), "{command}");
    }
    for other in [
        version.clone(),
        format!("v{version}-rc.1"),
        format!("v{version}.1"),
        format!("V{version}"),
        "v".to_owned(),
        String::new(),
    ] {
        for command in ["version", "names", "package", "verify"] {
            let out = dist(&[command], Some(&other));
            assert_eq!(out.status.code(), Some(1), "{command} on tag {other:?}");
            assert_eq!(out.stdout, b"", "{command} on tag {other:?}");
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(
                stderr.contains(&format!("is not v{version}")),
                "{command} on tag {other:?}: {stderr}"
            );
        }
    }
}

/// `verify` compares the set of names before it opens an archive, and an archive it cannot list is a failure with a
/// message, so those cases need no real archive. Inside one, a fourth file, a missing binary and a changed LICENSE
/// are refused here with an archive this test writes; the kind of executable and its execute permission need a binary
/// of the target and run on the ten real archives in the release workflow's `archives` job (the pass path only).
#[cfg(unix)]
#[test]
fn verify_refuses_a_directory_that_is_not_the_ten_archives() {
    let version = workspace_version();
    let dir = std::env::temp_dir().join(format!("persia-xtask-dist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let refused = |why: &str, needle: &str| {
        let out = dist(&["verify", dir.to_str().unwrap()], None);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{why}: {stderr}");
        assert_eq!(out.stdout, b"", "{why}");
        assert!(stderr.starts_with("dist: "), "{why}: {stderr}");
        assert!(stderr.contains(needle), "{why}: {stderr}");
    };
    let not_the_set = format!("does not hold exactly the archives of v{version}");
    refused("an empty directory", &not_the_set);
    let names = String::from_utf8(dist(&["names"], None).stdout).unwrap();
    let names: Vec<&str> = names.lines().collect();
    let (last, rest) = names.split_last().unwrap();
    for name in rest {
        std::fs::write(dir.join(name), "not an archive\n").unwrap();
    }
    refused("nine of the ten", &not_the_set);
    std::fs::write(dir.join(last), "not an archive\n").unwrap();
    refused("ten files that are not archives", "cannot list it");
    std::fs::write(dir.join("SHA256SUMS"), "").unwrap();
    refused("a file that is not one of the ten", &not_the_set);
    std::fs::remove_file(dir.join("SHA256SUMS")).unwrap();

    // Inside an archive: one real archive under the first name, which `verify` opens first and stops at. Both checks
    // come before the kind of executable, so its binary is any file.
    let stem = names[0].strip_suffix(".tar.gz").unwrap();
    let bin = BINS[0].split_once(':').unwrap().0;
    let staging = dir.with_extension("staging");
    let pack = |license: &str, files: &[&str]| {
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(staging.join(stem)).unwrap();
        std::fs::write(staging.join(stem).join("LICENSE"), license).unwrap();
        std::fs::write(staging.join(stem).join("NOTICE"), read("NOTICE")).unwrap();
        for file in files {
            std::fs::write(staging.join(stem).join(file), "not a binary\n").unwrap();
        }
        // As `package` writes it (macOS's tar would add `._<name>` entries).
        let tar = std::process::Command::new("tar")
            .env("COPYFILE_DISABLE", "1")
            .args(["--no-xattrs", "-czf"])
            .arg(dir.join(names[0]))
            .arg("-C")
            .arg(&staging)
            .arg(stem)
            .status()
            .unwrap();
        assert!(tar.success());
    };
    let license = read("LICENSE");
    pack(&license, &[bin, "README"]);
    refused("an archive with a fourth file", ".tar.gz holds:");
    pack(&license, &["LICENSE.txt"]);
    refused("an archive without its binary", ".tar.gz holds:");
    pack(&license.replacen("Apache", "apache", 1), &[bin]);
    refused(
        "an archive with another LICENSE",
        "LICENSE is not the repository's",
    );
    std::fs::remove_dir_all(&staging).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The lines of the top-level block `key:` of a workflow: after its line, up to the next line that is not indented.
fn block<'a>(workflow: &'a str, key: &str) -> Vec<&'a str> {
    workflow
        .lines()
        .skip_while(|l| code(l).trim_end() != format!("{key}:"))
        .skip(1)
        .take_while(|l| l.trim().is_empty() || l.starts_with(' '))
        .map(|l| code(l).trim())
        .filter(|l| !l.is_empty())
        .collect()
}

/// What makes `workflow` more than a dry run: a permission beyond the top-level `contents: read`, a secret, or a
/// step that publishes.
fn publishing_problems(workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if block(workflow, "permissions") != ["contents: read"] {
        problems.push("the top-level `permissions` are not exactly `contents: read`".to_owned());
    }
    let lines: Vec<&str> = workflow.lines().map(code).collect();
    if lines
        .iter()
        .filter(|l| l.trim_start().starts_with("permissions:"))
        .count()
        != 1
    {
        problems.push("a job has `permissions` of its own".to_owned());
    }
    for forbidden in [
        "secrets.",
        "github.token",
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "id-token",
        ": write",
        "gh release",
        "cargo publish",
        "git push",
        "environment:",
    ] {
        if lines.iter().any(|l| l.contains(forbidden)) {
            problems.push(format!(
                "`{forbidden}` in a workflow that publishes nothing"
            ));
        }
    }
    problems
}

#[test]
fn the_release_workflow_publishes_nothing_and_has_its_dry_run() {
    let workflow = read(WORKFLOW);
    assert_eq!(publishing_problems(&workflow), Vec::<String>::new());
    let on = block(&workflow, "on");
    // A version tag and no branch push (`tags` alone under `push`), and the dry run: a pull request that changes
    // what a release is built from (never `pull_request_target`, which would run with the base's token), and a
    // manual run. No other event.
    let keys: Vec<&str> = on.iter().copied().filter(|l| l.ends_with(':')).collect();
    assert_eq!(
        keys,
        [
            "push:",
            "tags:",
            "pull_request:",
            "paths:",
            "workflow_dispatch:"
        ],
        "{WORKFLOW}: the events under `on:`"
    );
    assert!(on.iter().any(|l| l.starts_with("- 'v[0-9]+.")), "{on:#?}");
    let paths: BTreeSet<&str> = on
        .iter()
        .filter_map(|l| l.strip_prefix("- '"))
        .filter_map(|l| l.strip_suffix('\''))
        .filter(|l| !l.starts_with("v["))
        .collect();
    assert_eq!(paths, BTreeSet::from(DRY_RUN_PATHS));
}

#[test]
fn a_workflow_that_could_publish_fails() {
    let dry = "name: release\n\non:\n  push:\n    tags:\n      - 'v[0-9]+.[0-9]+.[0-9]+'\n\n\
               permissions:\n  contents: read # only reads\n\njobs:\n  build:\n    runs-on: ubuntu-24.04\n    \
               steps:\n      # gh release create would publish\n      - run: bash scripts/dist.sh package\n";
    assert_eq!(publishing_problems(dry), Vec::<String>::new());
    for bad in [
        dry.replace("contents: read", "contents: write"),
        dry.replace("  contents: read", "  contents: read\n  id-token: write"),
        dry.replace("permissions:\n  contents: read # only reads\n\n", ""),
        dry.replace(
            "    runs-on:",
            "    permissions:\n      contents: read\n    runs-on:",
        ),
        dry.replace("bash scripts/dist.sh package", "gh release create v1"),
        dry.replace("bash scripts/dist.sh package", "cargo publish --workspace"),
        dry.replace(
            "bash scripts/dist.sh package",
            "echo ${{ secrets.CARGO_TOKEN }}",
        ),
    ] {
        assert!(!publishing_problems(&bad).is_empty(), "{bad}");
    }
}

#[test]
fn the_release_checklist_names_the_workflow_and_its_archives() {
    let checklist = read("docs/releasing.md");
    for needle in [WORKFLOW, "just dist", "<binary>-vX.Y.Z-<target>.tar.gz"] {
        assert!(
            checklist.contains(needle),
            "docs/releasing.md: no `{needle}`"
        );
    }
    for target in TARGETS {
        assert!(
            checklist.contains(&format!("`{target}`")),
            "docs/releasing.md does not name `{target}`"
        );
    }
}

// --- Pinned actions (SPEC §17) ---

/// The parts of a pinned `uses:` value, `owner/repo[/path]@<40 lowercase hex> # vX.Y.Z`: the action, the commit and
/// the version. `None` for a tag, a branch, a short SHA or a missing version comment.
fn pin(uses: &str) -> Option<(&str, &str, &str)> {
    let (reference, version) = uses.split_once(" # ")?;
    let (action, sha) = reference.split_once('@')?;
    let named = action.split('/').count() >= 2 && action.split('/').all(|part| !part.is_empty());
    let hex = sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let released = version
        .strip_prefix('v')
        .is_some_and(super::stability::is_version);
    (named && hex && released).then_some((action, sha, version))
}

/// The value of each `uses:` of a workflow (a step's or a job's), with its trailing comment; commented-out lines
/// are left out.
fn uses(workflow: &str) -> Vec<&str> {
    workflow
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.strip_prefix("- ").unwrap_or(l))
        .filter_map(|l| l.strip_prefix("uses: "))
        .collect()
}

#[test]
fn every_workflow_pins_its_actions_to_commits() {
    let dir = root().join(".github/workflows");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|f| {
            std::path::Path::new(f)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("yml") || e.eq_ignore_ascii_case("yaml"))
        })
        .collect();
    files.sort();
    assert!(files.iter().any(|f| f == "release.yml"), "{files:?}");
    let mut problems = Vec::new();
    // A repository's actions (`actions/cache/restore` and `actions/cache/save`) share one commit and version.
    let mut pins: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    let mut seen = 0;
    for file in &files {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        for value in uses(&text) {
            seen += 1;
            match pin(value) {
                Some((action, sha, version)) => {
                    let repository: Vec<&str> = action.split('/').take(2).collect();
                    pins.entry(repository.join("/"))
                        .or_default()
                        .insert((sha.to_owned(), version.to_owned()));
                }
                None => problems.push(format!(
                    "{file}: `uses: {value}` is not `<action>@<40-hex commit> # vX.Y.Z`"
                )),
            }
        }
    }
    assert!(seen > 10, "found {seen} `uses:` lines");
    for (repository, found) in pins {
        if found.len() > 1 {
            problems.push(format!(
                "{repository} is pinned to more than one commit or version: {found:?}"
            ));
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn a_tag_a_branch_or_an_uncommented_commit_is_not_a_pin() {
    let sha = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(
        pin(&format!("actions/checkout@{sha} # v7.0.1")),
        Some(("actions/checkout", sha, "v7.0.1"))
    );
    assert!(pin(&format!("actions/cache/restore@{sha} # v6.1.0")).is_some());
    for bad in [
        "actions/checkout@v7".to_owned(),
        "actions/checkout@main # v7.0.1".to_owned(),
        format!("actions/checkout@{sha}"),
        format!("actions/checkout@{sha} # v7"),
        format!("actions/checkout@{sha} # main"),
        format!("actions/checkout@{} # v7.0.1", "0".repeat(39)),
        format!("actions/checkout@{} # v7.0.1", sha.to_uppercase()),
        format!("checkout@{sha} # v7.0.1"),
        format!("actions/@{sha} # v7.0.1"),
    ] {
        assert_eq!(pin(&bad), None, "{bad}");
    }
    let workflow = "steps:\n  - uses: a/b@x # v1.0.0\n  # - uses: c/d@y\n  - name: n\n    uses: e/f@z\njobs:\n  j:\n    uses: g/h/.github/workflows/w.yml@q\n";
    assert_eq!(
        uses(workflow),
        ["a/b@x # v1.0.0", "e/f@z", "g/h/.github/workflows/w.yml@q"]
    );
}
