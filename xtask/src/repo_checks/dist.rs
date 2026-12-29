//! The release archives of the prebuilt binaries (ROADMAP 10.5.3): `.github/workflows/release.yml` and
//! `scripts/dist.sh`, and the pinned actions of every workflow.
//!
//! - **Targets.** The script's `TARGETS` are the five the roadmap names, the workflow's build matrix has one entry
//!   for each and no other, and each entry's runner is a machine of its target, named by its version (`ubuntu-24.04`,
//!   never `ubuntu-latest`): the script runs every binary it packages. The jobs outside the matrix name their runner's
//!   version too.
//! - **The glibc floor (ROADMAP 10.5.15).** The script's `GLIBC_FLOOR` is the number `docs/releasing.md` states, each
//!   Linux target is built in the manylinux image of that glibc and of its architecture, pinned by digest, with a
//!   checked rustup, and `scripts/dist.sh glibc` fails on a symbol table that asks for a newer glibc, weakly or not,
//!   or for none.
//! - **The Windows C runtime (ROADMAP 10.5.16).** The script builds the Windows target with `+crt-static`, refuses
//!   rustc flags from the environment, and `scripts/dist.sh imports` fails on headers that name a DLL outside the
//!   script's `WINDOWS_DLLS` (parts of Windows, no C runtime), a delay-loaded DLL, or none.
//! - **A Windows without the Visual C++ runtime (ROADMAP 10.5.22).** The Windows build job runs `bare-windows`, which
//!   starts both binaries in Microsoft's Nano Server image, pinned by digest, beside a control that needs the runtime;
//!   `scripts/dist.sh bare-report` fails on a report in which the runtime is there, a binary did not print its
//!   version, or the control did not fail for a missing DLL.
//! - **macOS without a Developer ID (ROADMAP 10.5.17).** The job `macos-install` runs the install paths of
//!   `docs/releasing.md` on a Mac of each architecture, from the archives the build uploaded, and `archives` waits for
//!   it. `scripts/dist.sh macos-install` is run with stand-ins up to the step no other machine can take (a `tar` that
//!   passes the quarantine mark on), and whole where the tests run on a Mac.
//! - **Binaries and names.** The script's `BINS` are `persia` from `persia-cli` and `persia-server` from
//!   `persia-server`, each a binary its crate builds; `scripts/dist.sh names` prints the ten archives
//!   `<binary>-v<version>-<target>.tar.gz` (`.zip` on Windows) for the workspace's version; and on a tag
//!   `scripts/dist.sh version` fails unless the tag is `v` + that version. `scripts/dist.sh verify` refuses a directory
//!   that does not hold exactly those ten, or holds a file it cannot list. `docs/releasing.md` names the workflow, the
//!   name form and every target.
//! - **Checksums and signatures (ROADMAP 10.5.4).** `scripts/dist.sh assets` prints the twenty-two files of a release;
//!   `checksums` writes `SHA256SUMS` and `verify-checksums` fails on a changed byte, a line that is not an archive's
//!   and a file that is not the release's; the identity a signature is checked against is the workflow on the
//!   version's tag, and `docs/releasing.md` gives a user that identity in the command the script runs; the release
//!   notes are the version's section of the changelog. Signing needs the workflow's identity and publishing a tag: the
//!   tests run the refusals of `sign`, `verify-release` and `publish`, and then all three with stand-ins for `cosign`
//!   and `gh`, which shows what the script does with their answers (a signature that does not verify, a changed file
//!   that does, a draft that is there already or differs from the upload: each stops it, and only a checked draft is
//!   published), for the workspace's version and, on a copy of the script, for a pre-release one. What cosign and
//!   Sigstore answer is the dry run's to show, and what GitHub does with a Release the first tag's.
//! - **Who may sign and who may publish.** The workflow runs on a version tag, on a pull request that changes the
//!   files a release is built from, and on request, and on no other event. Its token only reads, but in two jobs:
//!   `sign` has `id-token: write` and runs when `scripts/dist.sh signing` says so (a pushed tag, a manual run on a
//!   branch, a pull request of this repository that changes the workflow or the script), and `release` has
//!   `contents: write` and runs on a pushed tag. Each is compared with its expected text, line for line: actions of
//!   `actions/` and the script, and no step more. No other job has permissions of its own, in any form;
//!   no job reads a secret, and nothing but the script's `publish` publishes, which stops without a tag.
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

pub(super) fn workspace_version() -> String {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    manifest["workspace"]["package"]["version"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A line without its `#` comment (a whole-line one, or one after a space). A ` #` inside quotes is not a comment:
/// what follows it in a `run:` line is code.
pub(super) fn code(line: &str) -> &str {
    if line.trim_start().starts_with('#') {
        return "";
    }
    let (mut single, mut double, mut escaped, mut space) = (false, false, false, false);
    for (at, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && double {
            escaped = true;
        } else if c == '\'' && !double {
            single = !single;
        } else if c == '"' && !single {
            double = !double;
        } else if c == '#' && space && !single && !double {
            return line.get(..at - 1).unwrap_or_default();
        }
        space = c == ' ';
    }
    line
}

/// The elements of the bash array `name=( ... )` of `script`, written one per line.
pub(super) fn bash_array<'a>(script: &'a str, name: &str) -> Vec<&'a str> {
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

/// `bash scripts/dist.sh <args>`, without the variables of a GitHub run or of a caller that the script reads: CI
/// runs these tests inside a workflow run, where most of them are set.
#[cfg(unix)]
fn script(args: &[&str]) -> std::process::Command {
    script_at(&root().join(SCRIPT), args)
}

/// The same for a copy of the script at `file`: it works on the tree it is in (the directory above its own).
#[cfg(unix)]
fn script_at(file: &std::path::Path, args: &[&str]) -> std::process::Command {
    let mut bash = std::process::Command::new("bash");
    bash.arg(file).args(args);
    for name in [
        "GITHUB_REF_TYPE",
        "GITHUB_REF_NAME",
        "GITHUB_REF",
        "GITHUB_EVENT_NAME",
        "GITHUB_REPOSITORY",
        "PR_HEAD_REPOSITORY",
        "ACTIONS_ID_TOKEN_REQUEST_URL",
        "GH_TOKEN",
        "DIST_DIR",
    ] {
        bash.env_remove(name);
    }
    bash
}

/// Runs `bash scripts/dist.sh <args>` as on a tag `tag`, or as a dry run without one.
#[cfg(unix)]
fn dist(args: &[&str], tag: Option<&str>) -> std::process::Output {
    let mut bash = script(args);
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
    // A name that starts with a dot is a file of the directory too, with one dot or two.
    for hidden in [".hidden", "..hidden"] {
        std::fs::write(dir.join(hidden), "").unwrap();
        refused(
            "a hidden file beside the ten",
            &format!("It holds:\n{hidden}\n"),
        );
        std::fs::remove_file(dir.join(hidden)).unwrap();
    }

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

// --- The glibc floor of the Linux archives (ROADMAP 10.5.15) ---

/// The value of the script's constant `name=<value>`, written at the start of a line.
fn bash_constant<'a>(script: &'a str, name: &str) -> &'a str {
    let prefix = format!("{name}=");
    let mut values = script.lines().filter_map(|l| l.strip_prefix(&prefix));
    let value = values
        .next()
        .unwrap_or_else(|| panic!("{SCRIPT}: no `{name}=`"));
    assert!(values.next().is_none(), "{SCRIPT}: `{name}=` twice");
    code(value).trim()
}

/// The entries of a workflow's matrix, each the `key: value` lines from its `- target: <triple>` line to the next
/// entry or to the end of the list (a line indented less).
fn matrix_entries(workflow: &str) -> Vec<BTreeMap<&str, &str>> {
    let mut entries: Vec<BTreeMap<&str, &str>> = Vec::new();
    let mut indent = None;
    for line in workflow.lines() {
        let text = code(line).trim_end();
        let depth = text.len() - text.trim_start().len();
        let text = text.trim_start();
        if let Some(target) = text.strip_prefix("- target: ") {
            entries.push(BTreeMap::from([("target", target)]));
            indent = Some(depth);
        } else if indent.is_some_and(|i| depth > i) {
            if let (Some(entry), Some((key, value))) = (entries.last_mut(), text.split_once(": ")) {
                entry.insert(key, value.trim());
            }
        } else if !text.is_empty() {
            indent = None;
        }
    }
    entries
}

/// Why a matrix entry does not build its target against the glibc `floor`, if it does not: a Linux target is built in
/// the manylinux image of that glibc and of its architecture, pinned by digest, with the checksum of the rustup it
/// installs there; any other target has no container.
fn container_problem(entry: &BTreeMap<&str, &str>, floor: &str) -> Option<String> {
    let target = entry.get("target").copied().unwrap_or_default();
    let container = entry.get("container").copied();
    if !target.ends_with("-linux-gnu") {
        return container.map(|c| format!("{target} is built in a container (`{c}`)"));
    }
    let arch = target.split('-').next().unwrap_or_default();
    let image = format!("quay.io/pypa/manylinux_{}_{arch}", floor.replace('.', "_"));
    let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let pinned = container
        .and_then(|c| c.strip_prefix(&image))
        .and_then(|c| c.strip_prefix("@sha256:"))
        .is_some_and(hex);
    if !pinned {
        return Some(format!(
            "{target} is not built in `{image}@sha256:<digest>` (glibc {floor}): `{}`",
            container.unwrap_or_default()
        ));
    }
    (!entry.get("rustup_sha256").copied().is_some_and(hex))
        .then(|| format!("{target}: no `rustup_sha256` of 64 hex digits"))
}

#[test]
fn the_linux_targets_are_built_against_the_declared_glibc_floor() {
    let script = read(SCRIPT);
    let floor = bash_constant(&script, "GLIBC_FLOOR");
    assert!(
        super::stability::is_version(&format!("{floor}.0")),
        "{SCRIPT}: GLIBC_FLOOR is `{floor}`, not `<major>.<minor>`"
    );
    let workflow = read(WORKFLOW);
    let entries = matrix_entries(&workflow);
    assert_eq!(entries.len(), TARGETS.len(), "{entries:#?}");
    let problems: Vec<String> = entries
        .iter()
        .filter_map(|e| container_problem(e, floor))
        .collect();
    assert!(problems.is_empty(), "{WORKFLOW}: {problems:#?}");
    // The job runs in its entry's container, and installs there the rustup whose version the workflow names.
    for needle in [
        "container: ${{ matrix.container }}",
        "RUSTUP_SHA256: ${{ matrix.rustup_sha256 }}",
        "echo \"$RUSTUP_SHA256  rustup-init\" | sha256sum -c -",
        "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/$TARGET/rustup-init",
    ] {
        assert!(
            workflow.lines().any(|l| code(l).contains(needle)),
            "{WORKFLOW}: no `{needle}`"
        );
    }
    let rustup: Vec<&str> = workflow
        .lines()
        .filter_map(|l| code(l).trim().strip_prefix("RUSTUP_VERSION: "))
        .collect();
    assert!(
        matches!(rustup[..], [v] if super::stability::is_version(v)),
        "{WORKFLOW}: RUSTUP_VERSION is {rustup:?}"
    );
    // The page states the same number, and the script checks it where a Linux binary is built and where the ten
    // archives are checked.
    let checklist = read("docs/releasing.md");
    assert!(
        checklist.contains(&format!("glibc {floor} or newer")),
        "docs/releasing.md does not say `glibc {floor} or newer`"
    );
    assert_eq!(
        script
            .lines()
            .filter(|l| code(l).contains("| glibc \""))
            .count(),
        2,
        "{SCRIPT}: `package` and `verify` each pipe a binary's symbols to `glibc`"
    );
}

#[test]
fn a_linux_target_outside_the_floor_s_container_fails() {
    let digest = "a".repeat(64);
    let entry = |target: &'static str, container: Option<String>, rustup: Option<&'static str>| {
        let workflow = format!(
            "matrix:\n  include:\n    - target: {target}\n      os: x-1 # the runner\n{}{}    - target: other\n      os: y-2\nruns-on: z\n",
            container.map_or(String::new(), |c| format!("      container: {c} # a tag\n")),
            rustup.map_or(String::new(), |r| format!("      rustup_sha256: {r}\n")),
        );
        let entries = matrix_entries(&workflow);
        assert_eq!(entries.len(), 2, "{workflow}");
        assert_eq!(entries[1].len(), 2, "{workflow}");
        container_problem(&entries[0], "2.28")
    };
    let sum = "b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55";
    let image = |name: &str| Some(format!("quay.io/pypa/{name}@sha256:{digest}"));
    for (target, name) in [
        ("x86_64-unknown-linux-gnu", "manylinux_2_28_x86_64"),
        ("aarch64-unknown-linux-gnu", "manylinux_2_28_aarch64"),
    ] {
        assert_eq!(entry(target, image(name), Some(sum)), None);
    }
    assert_eq!(entry("aarch64-apple-darwin", None, None), None);
    let linux = "x86_64-unknown-linux-gnu";
    for (target, container, rustup) in [
        // On the runner itself, whose glibc is newer than the floor.
        (linux, None, Some(sum)),
        // Another glibc, another architecture, a tag instead of a digest, a short digest.
        (linux, image("manylinux_2_34_x86_64"), Some(sum)),
        (linux, image("manylinux_2_28_aarch64"), Some(sum)),
        (
            linux,
            Some("quay.io/pypa/manylinux_2_28_x86_64:latest".to_owned()),
            Some(sum),
        ),
        (
            linux,
            Some(format!(
                "quay.io/pypa/manylinux_2_28_x86_64@sha256:{}",
                digest.get(1..).unwrap_or_default()
            )),
            Some(sum),
        ),
        // A rustup that is not checked.
        (linux, image("manylinux_2_28_x86_64"), None),
        (linux, image("manylinux_2_28_x86_64"), Some("b1c8")),
        // A container where no floor is declared.
        (
            "x86_64-pc-windows-msvc",
            image("manylinux_2_28_x86_64"),
            None,
        ),
    ] {
        assert!(
            entry(target, container.clone(), rustup).is_some(),
            "{target} in {container:?} with {rustup:?}"
        );
    }
    assert_eq!(bash_constant("A=1 # one\nB=2.28\n", "B"), "2.28");
}

/// Runs `bash scripts/dist.sh <args>` as a dry run with the variables `env`, and `input` on its standard input.
#[cfg(unix)]
fn dist_with(args: &[&str], env: &[(&str, &str)], input: &str) -> std::process::Output {
    dist_at(&root().join(SCRIPT), args, env, input)
}

/// [`dist_with`] for a copy of the script at `file`.
#[cfg(unix)]
fn dist_at(
    file: &std::path::Path,
    args: &[&str],
    env: &[(&str, &str)],
    input: &str,
) -> std::process::Output {
    use std::io::Write as _;
    let mut bash = script_at(file, args);
    for (name, value) in env {
        bash.env(name, value);
    }
    let mut child = bash
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The script may stop before it reads its input: a closed pipe is not this test's failure.
    match child.stdin.take().unwrap().write_all(input.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => panic!("{e}"),
        _ => {}
    }
    child.wait_with_output().unwrap()
}

/// Runs `bash scripts/dist.sh <args>` as a dry run, with `input` on its standard input.
#[cfg(unix)]
fn dist_reading(args: &[&str], input: &str) -> std::process::Output {
    dist_with(args, &[], input)
}

/// The [T] of ROADMAP 10.5.15 without a second build: `package` and `verify` pipe `objdump -T <binary>` to the
/// command this test feeds, so a binary that needs a newer glibc than the floor fails both. The lines are in the
/// form objdump prints for an undefined dynamic symbol.
#[cfg(unix)]
#[test]
fn a_binary_that_needs_a_newer_glibc_than_the_floor_fails() {
    use std::fmt::Write as _;
    let script = read(SCRIPT);
    let floor = bash_constant(&script, "GLIBC_FLOOR");
    let (major, minor) = floor.split_once('.').unwrap();
    let minor: u32 = minor.parse().unwrap();
    let table = |versions: &[&str]| -> String {
        let mut text = String::from(
            "\npersia:     file format elf64-x86-64\n\nDYNAMIC SYMBOL TABLE:\n\
             0000000000000000  w   D  *UND*\t0000000000000000 __gmon_start__\n",
        );
        for (i, version) in versions.iter().enumerate() {
            let weak = if i % 2 == 0 { " " } else { "w" };
            writeln!(
                text,
                "0000000000000000  {weak}   DF *UND*\t0000000000000000 ({version}) symbol_{i}"
            )
            .unwrap();
        }
        text
    };
    let needs = |versions: &[&str]| {
        let out = dist_reading(&["glibc"], &table(versions));
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let at_floor = format!("GLIBC_{floor}");
    // At the floor or older: the newest version is printed. `2.4` is older than `2.28`, though it sorts after it.
    for (versions, newest) in [
        (vec![at_floor.as_str()], floor),
        (
            vec!["GLIBC_2.2.5", at_floor.as_str(), "GLIBC_2.4", "GLIBC_2.17"],
            floor,
        ),
        (vec!["GLIBC_2.4", "GLIBC_2.2.5", "GLIBC_2.3.4"], "2.4"),
        (vec!["GLIBC_2.17", "GLIBC_PRIVATE", "GCC_3.0"], "2.17"),
    ] {
        assert_eq!(
            needs(&versions),
            (Some(0), format!("{newest}\n"), String::new()),
            "{versions:?}"
        );
    }
    // Newer than the floor, by a minor or a major, strongly or weakly (the second symbol of a table is weak).
    let next = format!("{major}.{}", minor + 1);
    let far = format!("{major}.{}", minor * 10);
    let next_major = format!("{}.0", major.parse::<u32>().unwrap() + 1);
    for newer in [next.as_str(), far.as_str(), next_major.as_str()] {
        let symbol = format!("GLIBC_{newer}");
        for versions in [
            vec![symbol.as_str(), "GLIBC_2.17"],
            vec!["GLIBC_2.17", symbol.as_str(), at_floor.as_str()],
        ] {
            let (code, stdout, stderr) = needs(&versions);
            assert_eq!(
                (code, stdout.as_str()),
                (Some(1), ""),
                "{versions:?}: {stderr}"
            );
            assert_eq!(
                stderr,
                format!(
                    "dist: the binary needs glibc {newer}, newer than the declared floor {floor} (docs/releasing.md)\n"
                ),
                "{versions:?}"
            );
        }
    }
    // A table that names no glibc version is not passed either.
    for versions in [
        vec![],
        vec!["GLIBC_PRIVATE"],
        vec!["GCC_3.0", "GLIBCXX_3.4"],
    ] {
        let (code, stdout, stderr) = needs(&versions);
        assert_eq!(
            (code, stdout.as_str()),
            (Some(1), ""),
            "{versions:?}: {stderr}"
        );
        assert!(
            stderr.contains("no GLIBC_ version"),
            "{versions:?}: {stderr}"
        );
    }
}

// --- The C runtime of the Windows archives (ROADMAP 10.5.16) ---

/// The DLLs a Windows binary of a release may import, as the script lists them: parts of Windows, lower case.
const WINDOWS_DLLS: [&str; 7] = [
    "kernel32.dll",
    "ntdll.dll",
    "bcryptprimitives.dll",
    "api-ms-win-core-synch-l1-2-0.dll",
    "ws2_32.dll",
    "bcrypt.dll",
    "advapi32.dll",
];

/// Whether `dll` (lower case) is a C or C++ runtime of Visual Studio or the Universal CRT.
fn c_runtime(dll: &str) -> bool {
    [
        "vcruntime",
        "msvcp",
        "msvcr",
        "ucrtbase",
        "api-ms-win-crt-",
        "concrt",
        "vcomp",
    ]
    .iter()
    .any(|prefix| dll.starts_with(prefix))
}

#[test]
fn the_windows_binaries_link_the_c_runtime_statically_and_import_only_listed_dlls() {
    let script = read(SCRIPT);
    assert_eq!(
        bash_constant(&script, "WINDOWS_RUSTFLAGS"),
        "'-C target-feature=+crt-static'"
    );
    assert_eq!(bash_array(&script, "WINDOWS_DLLS"), WINDOWS_DLLS);
    for dll in WINDOWS_DLLS {
        assert_eq!(dll, dll.to_lowercase());
        assert!(!c_runtime(dll), "{SCRIPT}: `{dll}` is a C runtime");
    }
    // `package` gives the flags to the Windows target and checks the binary it built; `verify` checks it as packaged.
    for needle in [
        "export \"$flags=$WINDOWS_RUSTFLAGS\"",
        "dlls=\"$(headers \"$exe\" | imports \"$bin for $target\")\"",
        "dlls=\"$(headers \"$scratch/$stem/$bin\" | imports \"$archive: $bin\")\"",
    ] {
        assert!(
            script.lines().any(|l| code(l).contains(needle)),
            "{SCRIPT}: no `{needle}`"
        );
    }
    // No flag comes from the repository's cargo configuration either: the script's variable would hide a target's,
    // and a release of another target is built with none.
    let config = read(".cargo/config.toml");
    assert!(
        !config.lines().any(|l| code(l).contains("rustflags")),
        ".cargo/config.toml sets rustflags: scripts/dist.sh sets the flags of a release"
    );
    let workflow = read(WORKFLOW);
    assert!(
        !workflow.lines().any(|l| code(l).contains("RUSTFLAGS")),
        "{WORKFLOW} sets RUSTFLAGS: scripts/dist.sh sets the flags of a release, and refuses any other"
    );
    let checklist = read("docs/releasing.md");
    for needle in ["+crt-static", "Visual C++ Redistributable"] {
        assert!(
            checklist.contains(needle),
            "docs/releasing.md: no `{needle}`"
        );
    }
    for dll in WINDOWS_DLLS {
        assert!(
            checklist.contains(&format!("`{dll}`")),
            "docs/releasing.md does not name `{dll}`"
        );
    }
}

/// The headers of a Windows binary as `objdump -p` prints the parts the script reads: the data directory's entry for
/// delay imports, and one `DLL Name:` line for each imported DLL.
#[cfg(unix)]
fn pe_headers(dlls: &[&str], delay: Option<(&str, &str)>, indent: &str) -> String {
    use std::fmt::Write as _;
    let mut text = String::from(
        "\npersia.exe:     file format pei-x86-64\n\nThe Data Directory\n\
         Entry 1 00000000006ad2e4 00000104 Import Directory [parts of .idata]\n\
         Entry c 0000000000567000 00000480 Import Address Table Directory\n",
    );
    if let Some((address, size)) = delay {
        writeln!(text, "Entry d {address} {size} Delay Import Directory").unwrap();
    }
    text.push_str("Entry e 0000000000000000 00000000 CLR Runtime Header\n\nThe Import Tables\n");
    for dll in dlls {
        write!(
            text,
            " lookup 006ad4e8 time 00000000 fwd 00000000 name 006ad9d6 addr 00567000\n\n\
             {indent}DLL Name: {dll}\n{indent}vma:  Hint/Ord Member-Name Bound-To\n{indent}6ad9e4\t    0  WaitOnAddress\n\n"
        )
        .unwrap();
    }
    text
}

/// The [T] of ROADMAP 10.5.16 where no Windows binary can be built: `package` (on the Windows runner) and `verify`
/// pipe `objdump -p <binary>` to the command this test feeds, so a binary that imports a DLL outside the list fails
/// both. The second table is what the binaries imported before the leaf, with the C runtime linked dynamically.
#[cfg(unix)]
#[test]
fn a_windows_binary_that_imports_another_dll_fails() {
    const NONE: Option<(&str, &str)> = Some(("0000000000000000", "00000000"));
    let imports = |text: &str| {
        let out = dist_reading(&["imports"], text);
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    // The static binary: the four DLLs, `kernel32.dll` under both spellings the linker writes. GNU objdump indents
    // the names with a tab and llvm-objdump with spaces, and on Windows the lines end in CR LF.
    let listed = [
        "kernel32.dll",
        "api-ms-win-core-synch-l1-2-0.dll",
        "bcryptprimitives.dll",
        "KERNEL32.dll",
        "ntdll.dll",
    ];
    let sorted =
        "api-ms-win-core-synch-l1-2-0.dll\nbcryptprimitives.dll\nkernel32.dll\nntdll.dll\n";
    for indent in ["\t", "    "] {
        let text = pe_headers(&listed, NONE, indent);
        assert_eq!(imports(&text), (Some(0), sorted.to_owned(), String::new()));
        assert_eq!(
            imports(&text.replace('\n', "\r\n")),
            (Some(0), sorted.to_owned(), String::new())
        );
    }
    assert_eq!(
        imports(&pe_headers(&["KERNEL32.dll", "ntdll.dll"], NONE, "\t")),
        (
            Some(0),
            "kernel32.dll\nntdll.dll\n".to_owned(),
            String::new()
        )
    );
    // The server listens on TCP (ROADMAP 13.0.4): std, mio and socket2 import Windows Sockets.
    let mut server = listed.to_vec();
    server.push("WS2_32.dll");
    assert_eq!(
        imports(&pe_headers(&server, NONE, "\t")),
        (Some(0), format!("{sorted}ws2_32.dll\n"), String::new())
    );
    // The server serves TLS (ROADMAP 13.0.11): ring reads the system's random source from these two. What the
    // release dry run of the server's pull request printed: `imports advapi32.dll bcrypt.dll`.
    server.extend(["ADVAPI32.dll", "bcrypt.dll"]);
    let with_tls = "advapi32.dll\napi-ms-win-core-synch-l1-2-0.dll\nbcrypt.dll\nbcryptprimitives.dll\n\
                    kernel32.dll\nntdll.dll\nws2_32.dll\n";
    assert_eq!(
        imports(&pe_headers(&server, NONE, "\t")),
        (Some(0), with_tls.to_owned(), String::new())
    );

    let refused = |text: &str, needle: &str| {
        let (code, stdout, stderr) = imports(text);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{needle}: {stderr}");
        assert!(stderr.starts_with("dist: the binary"), "{stderr}");
        assert!(stderr.contains(needle), "{needle}: {stderr}");
    };
    // The dynamic C runtime, as measured before the leaf: every one of its seven DLLs is named.
    let dynamic = [
        "VCRUNTIME140.dll",
        "api-ms-win-crt-math-l1-1-0.dll",
        "api-ms-win-crt-string-l1-1-0.dll",
        "api-ms-win-crt-heap-l1-1-0.dll",
        "api-ms-win-crt-runtime-l1-1-0.dll",
        "api-ms-win-crt-stdio-l1-1-0.dll",
        "api-ms-win-crt-locale-l1-1-0.dll",
    ];
    let mut before: Vec<&str> = listed.to_vec();
    before.extend(dynamic);
    let mut names: Vec<String> = dynamic.iter().map(|d| d.to_lowercase()).collect();
    names.sort();
    refused(
        &pe_headers(&before, NONE, "\t"),
        &format!(
            "imports {}: not a DLL a release binary may import",
            names.join(" ")
        ),
    );
    // One DLL outside the list is enough, a part of Windows or not. `crypt32.dll` and `bcryptp.dll` beside the
    // listed `bcrypt.dll` and `bcryptprimitives.dll` guard a match by a part of a name.
    for other in [
        "CRYPT32.dll",
        "bcryptp.dll",
        "IPHLPAPI.DLL",
        "USERENV.dll",
        "vcruntime140_1.dll",
        "ucrtbase.dll",
        "zstd.dll",
    ] {
        let mut dlls = listed.to_vec();
        dlls.insert(2, other);
        refused(
            &pe_headers(&dlls, NONE, "    "),
            &format!("imports {}: not a DLL", other.to_lowercase()),
        );
    }
    // A delay-loaded DLL has no `DLL Name:` line: the directory entry that is not empty is refused.
    for delay in [
        ("00000000003cf73c", "00000040"),
        ("0000000000000000", "00000040"),
    ] {
        refused(&pe_headers(&listed, Some(delay), "\t"), "delay-loads a DLL");
    }
    // Text that is not the headers of a Windows binary is not passed.
    refused(
        &pe_headers(&listed, None, "\t"),
        "no `Delay Import Directory` line",
    );
    refused(&pe_headers(&[], NONE, "\t"), "no `DLL Name:` line");
    refused("", "no `DLL Name:` line");
}

// --- A start on a Windows without the Visual C++ runtime (ROADMAP 10.5.22) ---

#[test]
fn the_windows_binaries_are_started_in_a_container_without_the_visual_c_runtime() {
    let script = read(SCRIPT);
    // Microsoft's Nano Server, by digest, with the tag it was in a comment (`bash_constant` drops the comment).
    let image = bash_constant(&script, "WINDOWS_BARE_IMAGE");
    let digest = image
        .strip_prefix("mcr.microsoft.com/windows/nanoserver@sha256:")
        .unwrap_or_else(|| panic!("{SCRIPT}: `{image}` is not Nano Server by digest"));
    assert!(
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{SCRIPT}: `{digest}` is not a digest"
    );
    assert!(
        script
            .lines()
            .any(|l| l.starts_with("WINDOWS_BARE_IMAGE=") && l.contains(" # ltsc2025, 10.0.26100.")),
        "{SCRIPT}: the image's tag and Windows version are not in a comment beside its digest"
    );
    // STATUS_DLL_NOT_FOUND (0xC0000135) as a signed 32-bit number, which is how cmd prints it.
    assert_eq!(
        bash_constant(&script, "DLL_NOT_FOUND").parse::<i32>().ok(),
        Some(0xC000_0135_u32.cast_signed())
    );
    // The container looks for the runtime before it runs anything, runs each binary from its unpacked archive, and
    // the control last; the control is built with no flag and must need the runtime and start on the runner.
    for needle in [
        "'dir /a /s /b C:\\vcruntime140*.dll C:\\msvcp140*.dll 2>nul' 'echo [end]'",
        // The engine is waited for before the image is asked of it.
        "until said=\"$(docker version --format '{{.Server.Version}}' 2>&1)\"; do",
        "[ \"$tries\" -lt 24 ] || die \"the Docker engine does not answer after about two minutes: $said\"",
        "net start docker > /dev/null 2>&1 || true",
        "docker_engine",
        "printf '%s\\r\\n' \"echo [$bin.exe]\" \"C:\\\\bare\\\\$bin-v$version-$target\\\\$bin.exe --version\" \\",
        "printf '%s\\r\\n' 'echo [control.exe]' 'C:\\bare\\control.exe' 'echo [exit] %ERRORLEVEL%' 'echo [done]'",
        "(cd \"$work\" && rustc -o control.exe control.rs) || die \"rustc cannot build the control\"",
        "needs=\"$(headers \"$work/control.exe\" | tr -d '\\r' | grep -i -c 'DLL Name: vcruntime140\\.dll' || true)\"",
        "[ \"$needs\" = 1 ] || die \"the control does not import vcruntime140.dll: it would start anywhere, and shows nothing\"",
        "[ \"$said\" = control ] || die \"the control printed '$said' on this machine, not 'control'\"",
        "printf '%s\\n' \"$report\" | bare_report",
    ] {
        assert!(
            script.lines().any(|l| code(l).trim() == needle),
            "{SCRIPT}: no line `{needle}`"
        );
    }
    // The Windows build runs it, after the archives are written, and no other target does.
    let workflow = read(WORKFLOW);
    let all = jobs(&workflow);
    let (_, build) = all.iter().find(|(name, _)| *name == "build").unwrap();
    let at = build
        .iter()
        .position(|l| l.trim() == format!("run: bash {SCRIPT} bare-windows"))
        .unwrap_or_else(|| panic!("{WORKFLOW}: `build` does not run `bare-windows`"));
    let package = build
        .iter()
        .position(|l| l.contains(&format!("bash {SCRIPT} package")))
        .unwrap();
    assert!(
        package < at,
        "{WORKFLOW}: `bare-windows` runs before `package`"
    );
    assert_eq!(
        [build[at - 2].trim(), build[at - 1].trim()],
        [
            "if: endsWith(matrix.target, '-windows-msvc')",
            "shell: bash"
        ],
        "{WORKFLOW}: the step that runs `bare-windows`"
    );
    let checklist = read("docs/releasing.md");
    for needle in [
        "Nano Server",
        "`vcruntime140.dll`",
        "0xC0000135",
        "ROADMAP 10.5.22",
    ] {
        assert!(
            checklist.contains(needle),
            "docs/releasing.md: no `{needle}`"
        );
    }
}

/// What the container of `bare-windows` prints, as cmd prints it (CRLF): no runtime DLL found, each binary's
/// `--version` line and exit code, and the control's exit code.
#[cfg(unix)]
fn bare_report(
    runtime: &[&str],
    binaries: &[(&str, &str, &str)],
    control: &str,
    done: bool,
) -> String {
    use std::fmt::Write as _;
    let mut text = String::from("[runtime]\r\n");
    for dll in runtime {
        write!(text, "{dll}\r\n").unwrap();
    }
    text.push_str("[end]\r\n");
    for (exe, said, exit) in binaries {
        write!(text, "[{exe}]\r\n{said}[exit] {exit}\r\n").unwrap();
    }
    write!(text, "[control.exe]\r\n{control}\r\n").unwrap();
    if done {
        text.push_str("[done]\r\n");
    }
    text
}

/// The [T] of ROADMAP 10.5.22 where no Windows container runs: `bare-windows` pipes what its container printed to
/// the command this test feeds. The dry run shows the passing report on the runner; these are the reports that
/// must fail, each for what it does not show, and the first of them is what the runner itself would print.
#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)] // one list of reports, each refused for what it does not show
fn a_report_that_does_not_show_a_start_without_the_runtime_fails() {
    const MISSING: &str = "[exit] -1073741515";
    let version = workspace_version();
    let persia = format!("persia {version}\r\n");
    let server = format!("persia-server {version}\r\n");
    let both = [
        ("persia.exe", persia.as_str(), "0"),
        ("persia-server.exe", server.as_str(), "0"),
    ];
    let report = |text: &str| outcome(dist_reading(&["bare-report"], text));

    let (code, stdout, stderr) = report(&bare_report(&[], &both, MISSING, true));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stdout.starts_with("dist: no Visual C++ runtime DLL in the container; the 2 binaries"),
        "{stdout}"
    );

    let refused = |why: &str, text: &str, needle: &str| {
        let (code, stdout, stderr) = report(text);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{why}: {stderr}");
        assert!(
            stderr.starts_with("dist: ") && stderr.contains(needle),
            "{why}: {stderr}"
        );
    };
    refused(
        "the runtime is there and the control starts (the runner)",
        &bare_report(
            &["C:\\Windows\\System32\\vcruntime140.dll"],
            &both,
            "control\r\n[exit] 0",
            true,
        ),
        "this Windows has the Visual C++ runtime, so a start on it shows nothing",
    );
    refused(
        "only the C++ library of the runtime is there",
        &bare_report(
            &["C:\\Windows\\System32\\msvcp140.dll"],
            &both,
            MISSING,
            true,
        ),
        "this Windows has the Visual C++ runtime",
    );
    refused(
        "no runtime found, yet the control starts (a copy the search did not see)",
        &bare_report(&[], &both, "control\r\n[exit] 0", true),
        "the control, a program that needs vcruntime140.dll, did not fail for a missing DLL",
    );
    refused(
        "the control fails for another reason",
        &bare_report(&[], &both, "[exit] 1", true),
        "did not fail for a missing DLL (-1073741515)",
    );
    refused(
        "a binary needs the runtime: it fails as the control does",
        &bare_report(
            &[],
            &[("persia.exe", "", "-1073741515"), both[1]],
            MISSING,
            true,
        ),
        &format!("persia.exe did not print 'persia {version}' and end with 0"),
    );
    refused(
        "a binary is reported twice, and the second time it fails",
        &bare_report(
            &[],
            &[both[0], both[1], ("persia.exe", "", "-1073741515")],
            MISSING,
            true,
        ),
        &format!("persia.exe did not print 'persia {version}' and end with 0"),
    );
    refused(
        "the server prints another version",
        &bare_report(
            &[],
            &[
                both[0],
                ("persia-server.exe", "persia-server 9.9.9\r\n", "0"),
            ],
            MISSING,
            true,
        ),
        &format!("persia-server.exe did not print 'persia-server {version}' and end with 0"),
    );
    refused(
        "a binary prints its line and fails",
        &bare_report(
            &[],
            &[("persia.exe", persia.as_str(), "1"), both[1]],
            MISSING,
            true,
        ),
        "persia.exe did not print",
    );
    refused(
        "a binary was not run",
        &bare_report(&[], &both[..1], MISSING, true),
        "persia-server.exe did not print",
    );
    refused(
        "the container stopped before its end",
        &bare_report(&[], &both, MISSING, false),
        "does not end with `[done]`",
    );
    refused("nothing at all", "", "does not end with `[done]`");
    refused(
        "nothing looked for the runtime",
        &bare_report(&[], &both, MISSING, true).replacen("[runtime]\r\n[end]\r\n", "", 1),
        "no `[runtime]` section",
    );
}

/// `bare-windows` itself needs Windows and Docker: anywhere else it stops before it looks at the directory.
#[cfg(unix)]
#[test]
fn bare_windows_stops_on_a_machine_that_is_not_windows() {
    let missing =
        std::env::temp_dir().join(format!("persia-xtask-dist-none-{}", std::process::id()));
    for args in [
        &["bare-windows"][..],
        &["bare-windows", missing.to_str().unwrap()],
    ] {
        let (code, stdout, stderr) = outcome(dist(args, None));
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
        assert!(
            stderr.starts_with("dist: bare-windows runs a Windows container, which needs Windows and Docker: this is "),
            "{stderr}"
        );
    }
}

// --- macOS: the documented install paths (ROADMAP 10.5.17) ---

#[test]
fn the_macos_install_paths_run_on_a_mac_of_each_architecture_before_anything_is_signed() {
    let workflow = read(WORKFLOW);
    let all = jobs(&workflow);
    let job = |name: &str| {
        &all.iter()
            .find(|(job, _)| *job == name)
            .unwrap_or_else(|| panic!("{WORKFLOW}: no job `{name}`"))
            .1
    };
    let install = job("macos-install");
    let has = |line: &str| install.iter().any(|l| l.trim() == line);
    assert_eq!(job_value(install, "needs"), Some("build"));
    assert_eq!(job_value(install, "runs-on"), Some("${{ matrix.os }}"));
    // A Mac of each architecture: the two runners the build matrix names for the macOS targets, and no other.
    let mut built: Vec<&str> = matrix(&workflow)
        .into_iter()
        .filter(|(target, _)| target.ends_with("-apple-darwin"))
        .map(|(_, os)| os)
        .collect();
    built.sort_unstable();
    assert_eq!(built, ["macos-26", "macos-26-intel"]);
    assert!(
        has(&format!("os: [{}]", built.join(", "))),
        "{WORKFLOW}: `macos-install` does not run on {built:?}"
    );
    // It takes the macOS archives the build uploaded and runs the script on them, with what a Mac has: no toolchain.
    assert!(has("pattern: dist-*-apple-darwin"), "{install:#?}");
    assert!(
        has(&format!("run: bash {SCRIPT} macos-install target/dist")),
        "{install:#?}"
    );
    assert!(
        !install
            .iter()
            .any(|l| l.contains("rustup") || l.contains("cargo")),
        "{WORKFLOW}: `macos-install` installs a toolchain"
    );
    // Nothing is checksummed, signed or published while an install path fails.
    assert_eq!(
        job_value(job("archives"), "needs"),
        Some("[build, macos-install]")
    );

    let script = read(SCRIPT);
    assert_eq!(bash_constant(&script, "QUARANTINE"), "com.apple.quarantine");
    for needle in [
        "xattr -p \"$QUARANTINE\" \"$1\" > /dev/null 2>&1",
        "(cd \"$scratch/$bin/curl\" && curl --proto \"$proto\" --tlsv1.2 -fsSLO \"$address/$archive\") \\",
        "xattr -w \"$QUARANTINE\" \"0083;$(printf '%x' \"$(date +%s)\");Safari;$(uuidgen)\" \"$scratch/$bin/browser/$archive\" \\",
        "quarantined \"$scratch/$bin/browser/as-it-is/$stem/$bin\" \\",
        "xattr -d \"$QUARANTINE\" \"$scratch/$bin/browser/$archive\" \\",
        "xattr -dr \"$QUARANTINE\" \"$scratch/$bin/browser/as-it-is/$stem\" \\",
    ] {
        assert!(
            script.lines().any(|l| code(l).trim() == needle),
            "{SCRIPT}: no line `{needle}`"
        );
    }
    // The page gives the commands the script runs, and says what is and is not shown.
    let checklist = read("docs/releasing.md");
    let heading = "### macOS: Gatekeeper and the quarantine mark\n";
    let (_, rest) = checklist
        .split_once(heading)
        .unwrap_or_else(|| panic!("docs/releasing.md: no section `{}`", heading.trim()));
    let section = rest.split("\n### ").next().unwrap_or_default();
    for needle in [
        "curl --proto '=https' --tlsv1.2 -fLO https://github.com/tomiok/persiaDB/releases/download/vX.Y.Z/persia-vX.Y.Z-aarch64-apple-darwin.tar.gz",
        "tar -xzf persia-vX.Y.Z-aarch64-apple-darwin.tar.gz",
        "xattr -d com.apple.quarantine persia-vX.Y.Z-aarch64-apple-darwin.tar.gz",
        "xattr -dr com.apple.quarantine persia-vX.Y.Z-aarch64-apple-darwin",
        "Developer ID",
        "notarized",
        "`macos-26`",
        "`macos-26-intel`",
        "ROADMAP 10.5.17",
        "ROADMAP 10.5.25",
    ] {
        assert!(
            section.contains(needle),
            "docs/releasing.md, macOS: no `{needle}`"
        );
    }
}

/// A directory with the two macOS archives of `target` as `package` names them, each holding a stand-in binary: a
/// shell script that prints what `says` gives for the binary's name.
#[cfg(unix)]
fn mac_archives(test: &str, target: &str, says: &dyn Fn(&str) -> String) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let version = workspace_version();
    let dir = scratch(test);
    let staging = dir.with_extension("staging");
    let _ = std::fs::remove_dir_all(&staging);
    for entry in BINS {
        let bin = entry.split_once(':').unwrap().0;
        let stem = format!("{bin}-v{version}-{target}");
        std::fs::create_dir_all(staging.join(&stem)).unwrap();
        let file = staging.join(&stem).join(bin);
        std::fs::write(&file, format!("#!/bin/sh\necho '{}'\n", says(bin))).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        for text in ["LICENSE", "NOTICE"] {
            std::fs::write(staging.join(&stem).join(text), read(text)).unwrap();
        }
        let tar = std::process::Command::new("tar")
            .env("COPYFILE_DISABLE", "1")
            .args(["--no-xattrs", "-czf"])
            .arg(dir.join(format!("{stem}.tar.gz")))
            .arg("-C")
            .arg(&staging)
            .arg(&stem)
            .status()
            .unwrap();
        assert!(tar.success());
    }
    std::fs::remove_dir_all(&staging).unwrap();
    dir
}

/// A Mac's tools for a machine that is not one: the script takes it for a Mac (of the architecture `FAKE_MACHINE`,
/// 64-bit Arm without it), and the mark of a file is a file `<name>.mark` beside it.
/// - `curl` takes the script's own arguments and no other, adds them to `$FAKE_CURLS`, and copies the file: of a
///   `file://` address from its path, of an `https://` one from the directory `$FAKE_RELEASE`.
/// - `xattr` reads, writes and removes marks; each one `-w` writes is also added to `$FAKE_MARKS`.
/// - `tar` is the machine's own (`@TAR@`), and with `FAKE_TAR_PASSES` it does what the Mac's does: every file it
///   unpacks from a marked archive gets the archive's mark.
/// - `codesign` says what the linker's signature of an Apple silicon binary reads as.
#[cfg(unix)]
const FAKE_MAC: [(&str, &str); 6] = [
    (
        "codesign",
        "#!/bin/sh\n[ \"$1\" = -dv ] && [ \"$#\" = 2 ] || exit 64\necho 'Signature=adhoc' >&2\n",
    ),
    (
        "curl",
        "#!/bin/sh\n[ \"$#\" = 5 ] && [ \"$1\" = --proto ] && [ \"$3\" = --tlsv1.2 ] && [ \"$4\" = -fsSLO ] || exit 64\nprintf '%s\\n' \"$*\" >> \"$FAKE_CURLS\"\ncase \"$2 $5\" in\n    '=file file://'*) from=\"${5#file://}\" ;;\n    '=https https://'*) from=\"$FAKE_RELEASE/${5##*/}\" ;;\n    *) exit 64 ;;\nesac\n[ -f \"$from\" ] || exit 22\ncp \"$from\" .\n",
    ),
    (
        "tar",
        "#!/bin/sh\n\"@TAR@\" \"$@\" || exit\n[ \"$1\" = -xzf ] && [ -n \"${FAKE_TAR_PASSES:-}\" ] && [ -f \"$2.mark\" ] || exit 0\n[ \"$3\" = -C ] || exit 64\nfind \"$4\" -type f ! -name '*.mark' | while read -r file; do\n    cp \"$2.mark\" \"$file.mark\" || exit\ndone\n",
    ),
    (
        "uname",
        "#!/bin/sh\ncase \"$1\" in\n    -s) echo Darwin ;;\n    -m) echo \"${FAKE_MACHINE:-arm64}\" ;;\n    *) exit 64 ;;\nesac\n",
    ),
    (
        "xattr",
        "#!/bin/sh\n[ \"$2\" = com.apple.quarantine ] || exit 64\ncase \"$1\" in\n    -p) cat \"$3.mark\" 2> /dev/null ;;\n    -w) printf '%s\\n' \"$3\" | tee -a \"$FAKE_MARKS\" > \"$4.mark\" ;;\n    -d) rm \"$3.mark\" ;;\n    -dr) find \"$3\" -name '*.mark' -exec rm {} + ;;\n    *) exit 64 ;;\nesac\n",
    ),
    (
        "uuidgen",
        "#!/bin/sh\necho 01234567-89AB-CDEF-0123-456789ABCDEF\n",
    ),
];

/// A directory of [`FAKE_MAC`]'s tools, first on the `PATH` of each run of `macos-install`.
#[cfg(unix)]
struct FakeMac {
    bin: std::path::PathBuf,
    path: String,
}

#[cfg(unix)]
impl FakeMac {
    fn new(test: &str) -> Self {
        let bin = scratch(test);
        // The machine's own `tar`, wherever it is: the stand-in runs it by its path.
        let tar = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("tar"))
            .find(|file| file.is_file())
            .expect("a `tar` on PATH");
        for (name, text) in FAKE_MAC {
            Self::tool(
                &bin.join(name),
                &text.replace("@TAR@", tar.to_str().unwrap()),
            );
        }
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        Self { bin, path }
    }

    /// Writes the executable script `file`.
    fn tool(file: &std::path::Path, text: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::write(file, text).unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The marks `xattr -w` wrote in the last run, one a line; the file is not there when it wrote none.
    fn marks(&self) -> std::path::PathBuf {
        self.bin.join("marks")
    }

    /// The arguments of each `curl` of the last run, one call a line.
    fn curls(&self) -> Vec<String> {
        std::fs::read_to_string(self.bin.join("curls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// `macos-install <source>` with the stand-ins, and with `env` after their own variables.
    fn run(&self, source: &str, env: &[(&str, &str)]) -> (Option<i32>, String, String) {
        self.run_at(&root().join(SCRIPT), &["macos-install", source], env)
    }

    /// The same for the copy of the script at `script` and its arguments. The run has a temporary directory of its
    /// own, and must leave it empty however it ends.
    fn run_at(
        &self,
        script: &std::path::Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> (Option<i32>, String, String) {
        let (marks, curls, tmp) = (self.marks(), self.bin.join("curls"), self.bin.join("tmp"));
        for log in [&marks, &curls] {
            let _ = std::fs::remove_file(log);
        }
        std::fs::create_dir_all(&tmp).unwrap();
        let mut all = vec![
            ("PATH", self.path.as_str()),
            ("TMPDIR", tmp.to_str().unwrap()),
            ("FAKE_MARKS", marks.to_str().unwrap()),
            ("FAKE_CURLS", curls.to_str().unwrap()),
        ];
        all.extend_from_slice(env);
        let out = outcome(dist_at(script, args, &all, ""));
        let left: Vec<_> = std::fs::read_dir(&tmp)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{args:?}: the run left {left:?} behind");
        out
    }
}

/// What a whole run of `macos-install` prints for `target`'s archives fetched from `address`, with [`FAKE_MAC`].
#[cfg(unix)]
fn mac_said(target: &str, address: &str) -> String {
    use std::fmt::Write as _;
    let version = workspace_version();
    let mut said = String::new();
    for entry in BINS {
        let bin = entry.split_once(':').unwrap().0;
        writeln!(
            said,
            "dist: {bin}-v{version}-{target}.tar.gz from {address}: '{bin} {version}' after curl and tar, after \
             xattr -d on a marked archive, and after xattr -dr on its unpacked directory; tar passes the mark on\n\
             Signature=adhoc"
        )
        .unwrap();
    }
    said
}

/// `macos-install` on a machine that is not a Mac, with [`FAKE_MAC`]: which archive it asks for and how, the first
/// run, the mark it gives the copy a browser would have left, and both remedies. With a `tar` that passes no mark on
/// it must stop: the page says the Mac's does.
#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)] // one walk through the command: every step of it, then every way it stops
fn macos_install_checks_each_step_and_stops_when_tar_passes_no_mark_on() {
    let version = workspace_version();
    let mac = FakeMac::new("fake-mac");
    let arm = "aarch64-apple-darwin";
    // The directory by its real path, which is what the script prints (a Mac's temporary directory is a link).
    let good = mac_archives("mac-good", arm, &|bin| format!("{bin} {version}"))
        .canonicalize()
        .unwrap();
    let source = good.to_str().unwrap();

    // With a `tar` that passes the mark on, as the Mac's does: every path, for both binaries, and nothing else said.
    let (code, stdout, stderr) = mac.run(source, &[("FAKE_TAR_PASSES", "1")]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(stdout, mac_said(arm, &format!("file://{source}")));
    let asked: Vec<String> = BINS
        .iter()
        .map(|entry| {
            let bin = entry.split_once(':').unwrap().0;
            format!("--proto =file --tlsv1.2 -fsSLO file://{source}/{bin}-v{version}-{arm}.tar.gz")
        })
        .collect();
    assert_eq!(mac.curls(), asked);
    assert_eq!(
        std::fs::read_to_string(mac.marks())
            .unwrap()
            .lines()
            .count(),
        BINS.len(),
        "one mark for each archive"
    );

    // A step that does not do what the page says stops the run: a `curl` that marks its download, and an `xattr -d`
    // and an `xattr -dr` that take nothing off.
    let odd = mac.bin.join("odd");
    let deaf = |flag: &str| {
        format!(
            "#!/bin/sh\n[ \"$1\" = {flag} ] && exit 0\nexec \"{}\" \"$@\"\n",
            mac.bin.join("xattr").display()
        )
    };
    let marking = format!(
        "#!/bin/sh\n\"{}\" \"$@\" || exit\nfor last; do :; done\n: > \"${{last##*/}}.mark\"\n",
        mac.bin.join("curl").display()
    );
    let still = "/persia still carries com.apple.quarantine, and Gatekeeper refuses such a binary on a user's Mac\n";
    for (tool, text, starts, ends) in [
        (
            "curl",
            marking,
            format!(
                "dist: persia-v{version}-{arm}.tar.gz, downloaded with curl, carries com.apple.quarantine: \
                 docs/releasing.md says curl leaves none\n"
            ),
            "",
        ),
        (
            "xattr",
            deaf("-d"),
            "dist: xattr -d on the archive, then tar: ".to_owned(),
            still,
        ),
        (
            "xattr",
            deaf("-dr"),
            "dist: tar, then xattr -dr on the directory: ".to_owned(),
            still,
        ),
    ] {
        let _ = std::fs::remove_dir_all(&odd);
        std::fs::create_dir_all(&odd).unwrap();
        FakeMac::tool(&odd.join(tool), &text);
        let first = format!("{}:{}", odd.display(), mac.path);
        let (code, stdout, stderr) = mac.run(
            source,
            &[("PATH", first.as_str()), ("FAKE_TAR_PASSES", "1")],
        );
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
        assert!(
            stderr.starts_with(&starts)
                && stderr.ends_with(ends)
                && (stderr == starts) == ends.is_empty(),
            "{stderr}"
        );
    }

    // With a `tar` that passes no mark on, the run stops where the page would be wrong.
    let (code, stdout, stderr) = mac.run(source, &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "dist: tar did not pass com.apple.quarantine from persia-v{version}-{arm}.tar.gz on to persia: \
             docs/releasing.md says it does\n"
        )
    );
    // The copy was marked as Safari marks a download: flags, the time in hexadecimal, the browser, an identifier.
    let mark = std::fs::read_to_string(mac.marks()).unwrap();
    let fields: Vec<&str> = mark.trim_end().split(';').collect();
    assert_eq!(fields.len(), 4, "{mark}");
    assert_eq!((fields[0], fields[2]), ("0083", "Safari"), "{mark}");
    assert!(
        u64::from_str_radix(fields[1], 16).is_ok_and(|seconds| seconds > 0x6000_0000),
        "{mark}"
    );
    assert_eq!(fields[3], "01234567-89AB-CDEF-0123-456789ABCDEF");

    // A Mac of the other architecture asks for the other archives, which this directory does not hold.
    let (code, stdout, stderr) = mac.run(source, &[("FAKE_MACHINE", "x86_64")]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "dist: curl cannot download file://{source}/persia-v{version}-x86_64-apple-darwin.tar.gz\n"
        )
    );
    let (code, _, stderr) = mac.run(source, &[("FAKE_MACHINE", "riscv64")]);
    assert_eq!(
        (code, stderr.as_str()),
        (
            Some(1),
            "dist: no macOS archive is built for a riscv64 machine\n"
        )
    );
    // A binary that prints another version stops the first path, before any mark is written.
    let other = mac_archives("mac-other", arm, &|bin| format!("{bin} 9.9.9"));
    let (code, stdout, stderr) = mac.run(other.to_str().unwrap(), &[("FAKE_TAR_PASSES", "1")]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with("dist: curl and tar: ")
            && stderr.ends_with(&format!(
                "/persia --version printed 'persia 9.9.9', not 'persia {version}'\n"
            )),
        "{stderr}"
    );
    assert!(!mac.marks().exists());
    for dir in [&mac.bin, &good, &other] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Where `macos-install` takes the archives from: a directory, or the `https://` address a Release's files are
/// under, which is the form that closes ROADMAP 10.5.17 and that no run of the workflow takes. Here the address is
/// answered by [`FAKE_MAC`]'s `curl`, so this shows what the script asks for, not what GitHub serves.
#[cfg(unix)]
#[test]
fn macos_install_takes_a_directory_or_the_https_address_of_a_release() {
    let version = workspace_version();
    let mac = FakeMac::new("fake-mac-source");
    let intel = "x86_64-apple-darwin";
    let files = mac_archives("mac-release", intel, &|bin| format!("{bin} {version}"));
    let env = [
        ("FAKE_MACHINE", "x86_64"),
        ("FAKE_TAR_PASSES", "1"),
        ("FAKE_RELEASE", files.to_str().unwrap()),
    ];
    // The address with and without a `/` at its end: each file is asked for under it, over https alone.
    let address = format!("https://github.com/tomiok/persiaDB/releases/download/v{version}");
    for source in [address.clone(), format!("{address}/")] {
        let (code, stdout, stderr) = mac.run(&source, &env);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        assert_eq!(stdout, mac_said(intel, &address));
        let asked: Vec<String> = BINS
            .iter()
            .map(|entry| {
                let bin = entry.split_once(':').unwrap().0;
                format!("--proto =https --tlsv1.2 -fsSLO {address}/{bin}-v{version}-{intel}.tar.gz")
            })
            .collect();
        assert_eq!(mac.curls(), asked);
    }
    // With no source it is `target/dist` of the script's own tree, which `just dist` fills, and the release job names
    // that directory as it is: either way curl is given its full path.
    let tree = script_tree("mac-tree", &version, None)
        .canonicalize()
        .unwrap();
    let dist = tree.join("target/dist");
    std::fs::create_dir_all(&dist).unwrap();
    for file in std::fs::read_dir(&files).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), dist.join(file.file_name())).unwrap();
    }
    for args in [&["macos-install"][..], &["macos-install", "target/dist"]] {
        let (code, stdout, stderr) = mac.run_at(&tree.join(SCRIPT), args, &env[..2]);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        assert_eq!(
            stdout,
            mac_said(intel, &format!("file://{}", dist.display()))
        );
    }
    // A Release that does not hold this Mac's archive.
    let (code, stdout, stderr) = mac.run(&address, &[("FAKE_RELEASE", files.to_str().unwrap())]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "dist: curl cannot download {address}/persia-v{version}-aarch64-apple-darwin.tar.gz\n"
        )
    );
    // A source that is neither a directory nor an https:// address, an http:// one included: no curl runs.
    for source in [
        "http://example.com/files",
        files.join("none").to_str().unwrap(),
    ] {
        let (code, _, stderr) = mac.run(source, &env);
        assert_eq!(
            (code, stderr.as_str()),
            (
                Some(1),
                format!("dist: {source} is neither a directory nor an https:// address\n").as_str()
            )
        );
        assert_eq!(mac.curls(), Vec::<String>::new());
    }
    for dir in [&mac.bin, &files, &tree] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A directory whose path curl would misread as a `file://` address is refused by name; every other one is curl's to
/// read.
#[cfg(unix)]
#[test]
fn macos_install_refuses_a_directory_curl_would_misread() {
    let version = workspace_version();
    let mac = FakeMac::new("fake-mac-odd");
    let intel = "x86_64-apple-darwin";
    let env = [("FAKE_MACHINE", "x86_64"), ("FAKE_TAR_PASSES", "1")];
    // A directory whose path curl would not read as a `file://` address is refused by its name, before any curl.
    let odd = scratch("mac-odd").canonicalize().unwrap();
    for name in [
        "with space",
        "with\ttab",
        "with#hash",
        "with%41",
        "with?mark",
        "with[bracket",
        "with]bracket",
        "with{brace",
        "with}brace",
    ] {
        let dir = odd.join(name);
        std::fs::create_dir(&dir).unwrap();
        let (code, stdout, stderr) = mac.run(dir.to_str().unwrap(), &env);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
        assert_eq!(
            stderr,
            format!(
                "dist: {} cannot be written as a file:// address: move the archives to a directory whose path has \
                 no space and none of % # ? [ ] {{ }}\n",
                dir.display()
            )
        );
        assert_eq!(mac.curls(), Vec::<String>::new());
    }
    // Every other character is curl's to read, and it is asked: these directories hold no archive.
    for name in [
        "with@at",
        "with,comma:colon=equals",
        "with(paren)+plus~tilde",
        "with\\backslash",
        "with-é",
    ] {
        let dir = odd.join(name);
        std::fs::create_dir(&dir).unwrap();
        let (code, stdout, stderr) = mac.run(dir.to_str().unwrap(), &env);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
        assert_eq!(
            stderr,
            format!(
                "dist: curl cannot download file://{}/persia-v{version}-{intel}.tar.gz\n",
                dir.display()
            )
        );
    }
    for dir in [&mac.bin, &odd] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// On a machine that is not a Mac, and without the stand-ins, `macos-install` stops at once.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn macos_install_stops_on_a_machine_that_is_not_a_mac() {
    let (code, stdout, stderr) = outcome(dist(&["macos-install"], None));
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with(
            "dist: macos-install runs the install paths of docs/releasing.md for macOS: this is "
        ),
        "{stderr}"
    );
}

/// The whole of `macos-install` where the tests run on a Mac (CI's macOS test job): the real `curl`, `xattr` and
/// `tar` on stand-in archives of this machine's architecture. The release workflow's `macos-install` job runs it on
/// the real ones.
#[cfg(target_os = "macos")]
#[test]
fn macos_install_runs_every_documented_path_on_a_mac() {
    let version = workspace_version();
    let target = if cfg!(target_arch = "aarch64") {
        "aarch64-apple-darwin"
    } else {
        "x86_64-apple-darwin"
    };
    let good = mac_archives("mac-real", target, &|bin| format!("{bin} {version}"));
    let (code, stdout, stderr) = outcome(dist(&["macos-install", good.to_str().unwrap()], None));
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let said: Vec<&str> = stdout.lines().filter(|l| l.starts_with("dist: ")).collect();
    assert_eq!(said.len(), BINS.len(), "{stdout}");
    for (line, entry) in said.iter().zip(BINS) {
        let bin = entry.split_once(':').unwrap().0;
        assert!(
            line.starts_with(&format!(
                "dist: {bin}-v{version}-{target}.tar.gz from file://"
            )) && line.ends_with("; tar passes the mark on"),
            "{line}"
        );
    }
    // The second binary prints another version: the first passes every path, and the run fails at the second.
    let other = mac_archives("mac-real-other", target, &|bin| {
        if bin == "persia" {
            format!("{bin} {version}")
        } else {
            format!("{bin} 9.9.9")
        }
    });
    let (code, stdout, stderr) = outcome(dist(&["macos-install", other.to_str().unwrap()], None));
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stdout.starts_with(&format!(
            "dist: persia-v{version}-{target}.tar.gz from file://"
        )),
        "{stdout}"
    );
    assert!(
        stderr.starts_with("dist: curl and tar: ")
            && stderr.contains("printed 'persia-server 9.9.9'"),
        "{stderr}"
    );
    for dir in [good, other] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// `package` builds with the rustc flags the script sets: with one of cargo's variables for them in the environment
/// it stops before it looks for a compiler.
#[cfg(unix)]
#[test]
fn package_refuses_rustc_flags_from_the_environment() {
    for (name, value) in [
        ("RUSTFLAGS", "-C target-cpu=native"),
        ("RUSTFLAGS", ""),
        ("CARGO_ENCODED_RUSTFLAGS", "-Ctarget-feature=-crt-static"),
        ("CARGO_BUILD_RUSTFLAGS", "-C debuginfo=2"),
        ("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS", ""),
        (
            "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
            "-C link-arg=-s",
        ),
    ] {
        let mut bash = std::process::Command::new("bash");
        bash.arg(root().join(SCRIPT)).arg("package");
        for other in [
            "GITHUB_REF_TYPE",
            "GITHUB_REF_NAME",
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
        ] {
            bash.env_remove(other);
        }
        // No compiler to find, should the refusal ever be gone: the test then fails without building a release.
        let out = bash
            .env(name, value)
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{name}: {stderr}");
        assert_eq!(out.stdout, b"", "{name}");
        assert_eq!(
            stderr,
            format!(
                "dist: {name} is set: a release is built with the rustc flags of scripts/dist.sh alone\n"
            ),
            "{name}"
        );
    }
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

// --- Who may sign and who may publish (ROADMAP 10.5.4) ---

/// The jobs of a workflow, in order: each name with the lines of its block, without comments and blank lines, with
/// their indentation.
pub(super) fn jobs(workflow: &str) -> Vec<(&str, Vec<&str>)> {
    let mut jobs: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut inside = false;
    for line in workflow.lines() {
        let text = code(line).trim_end();
        if text.is_empty() {
            continue;
        }
        let depth = text.len() - text.trim_start().len();
        if depth == 0 {
            inside = text == "jobs:";
            continue;
        }
        if !inside {
            continue;
        }
        if depth == 2 {
            jobs.push((text.trim().trim_end_matches(':'), Vec::new()));
        } else if let Some((_, lines)) = jobs.last_mut() {
            lines.push(text);
        }
    }
    jobs
}

/// The value of a job's own key `key: <value>` (a key of the job, not of a step), if it has one on its line.
fn job_value<'a>(lines: &[&'a str], key: &str) -> Option<&'a str> {
    let prefix = format!("    {key}: ");
    lines
        .iter()
        .find_map(|l| l.strip_prefix(&prefix))
        .map(str::trim)
}

/// The entries of a job's own block `key:`, trimmed: the lines indented under it.
fn job_block<'a>(lines: &[&'a str], key: &str) -> Option<Vec<&'a str>> {
    let start = lines.iter().position(|l| *l == format!("    {key}:"))?;
    Some(
        lines[start + 1..]
            .iter()
            .take_while(|l| l.starts_with("      "))
            .map(|l| l.trim())
            .collect(),
    )
}

/// The two jobs with more than a reading token: their permissions, the condition they run on, the jobs before, and
/// the actions they may run. `sign` has the identity cosign signs with, and runs when the `version` job says so
/// (`scripts/dist.sh signing`). `release` can write to the repository, and runs on a pushed tag.
const PRIVILEGED: [Privileged; 2] = [
    Privileged {
        job: "sign",
        permissions: &["contents: read", "id-token: write"],
        condition: "needs.version.outputs.sign == 'true'",
        needs: "[version, archives]",
        actions: &[
            "actions/checkout",
            "actions/download-artifact",
            "actions/upload-artifact",
        ],
    },
    Privileged {
        job: "release",
        permissions: &["contents: write"],
        condition: "github.event_name == 'push' && github.ref_type == 'tag'",
        needs: "sign",
        actions: &["actions/checkout", "actions/download-artifact"],
    },
];

/// A job of [`PRIVILEGED`].
struct Privileged {
    job: &'static str,
    permissions: &'static [&'static str],
    condition: &'static str,
    needs: &'static str,
    actions: &'static [&'static str],
}

/// The keys a job with more than a reading token may have: no container, service, environment, variable, matrix
/// or called workflow.
const PRIVILEGED_KEYS: [&str; 6] = [
    "needs",
    "if",
    "runs-on",
    "timeout-minutes",
    "permissions",
    "steps",
];

/// The `sign` job, whole: its lines without comments and with each action's commit as `<pin>`. A job that holds the
/// identity runs these steps and no other, so a change to it is a change to this text too.
const SIGN_JOB: &str = r#"    needs: [version, archives]
    if: needs.version.outputs.sign == 'true'
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
      id-token: write
    steps:
      - uses: actions/checkout@<pin>
        with:
          persist-credentials: false
      - uses: actions/download-artifact@<pin>
        with:
          pattern: dist-*
          path: target/dist
          merge-multiple: true
      - uses: actions/download-artifact@<pin>
        with:
          name: checksums
          path: target/dist
      - name: Install the pinned cosign
        run: |
          bash scripts/dist.sh cosign-install "$RUNNER_TEMP/cosign"
          echo "$RUNNER_TEMP/cosign" >> "$GITHUB_PATH"
      - name: Sign SHA256SUMS and each archive
        run: bash scripts/dist.sh sign target/dist
      - name: Every signature verifies, and no archive with one byte changed passes
        run: |
          bash scripts/dist.sh verify-release target/dist
          {
            echo '## Signed'
            echo "Identity: \`$(bash scripts/dist.sh identity)\`"
            echo '```'
            (cd target/dist && ls -l)
            echo '```'
          } >> "$GITHUB_STEP_SUMMARY"
      - name: What the tag would publish
        if: github.ref_type != 'tag'
        run: bash scripts/dist.sh publish target/dist
      - uses: actions/upload-artifact@<pin>
        with:
          name: release-assets
          path: target/dist/*
          if-no-files-found: error
          retention-days: 7
          compression-level: 0
"#;

/// The `release` job, whole, in the same form: the one job that can write to the repository runs the checkout, the
/// download of the signed files and the script, and nothing else.
const RELEASE_JOB: &str = r#"    needs: sign
    if: github.event_name == 'push' && github.ref_type == 'tag'
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: write
    steps:
      - uses: actions/checkout@<pin>
        with:
          persist-credentials: false
      - uses: actions/download-artifact@<pin>
        with:
          name: release-assets
          path: target/dist
      - name: Install the pinned cosign
        run: |
          bash scripts/dist.sh cosign-install "$RUNNER_TEMP/cosign"
          echo "$RUNNER_TEMP/cosign" >> "$GITHUB_PATH"
      - name: Draft the Release, check its assets as downloaded, publish it
        env:
          GH_TOKEN: ${{ github.token }}
          GH_REPO: ${{ github.repository }}
        run: bash scripts/dist.sh publish target/dist
"#;

/// The lines of the job `name` as [`SIGN_JOB`] writes them: without comments and blank lines, an action's commit
/// replaced by `<pin>` (the pins are held by `every_workflow_pins_its_actions_to_commits`).
fn job_text(workflow: &str, name: &str) -> String {
    let mut text = String::new();
    for (_, lines) in jobs(workflow).iter().filter(|(job, _)| *job == name) {
        for line in lines {
            let line = match line.split_once('@') {
                Some((action, commit))
                    if line.trim_start().starts_with("- uses: ")
                        && commit.len() == 40
                        && commit.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    format!("{action}@<pin>")
                }
                _ => (*line).to_owned(),
            };
            text.push_str(&line);
            text.push('\n');
        }
    }
    text
}

/// What gives `workflow` more than ROADMAP 10.5.4 decided: a job other than `sign` and `release` with permissions of
/// its own, either of those with other permissions, another condition, other jobs before it, a key or an action
/// outside its list, permissions written in another form than a block of the workflow or of a job, a YAML anchor or
/// alias (which would bring lines these checks do not read), a checkout that keeps the token in the repository's
/// configuration, the token named outside `release`, a secret, an environment, or a step that publishes by itself
/// (the script's `publish` is the one path, and it stops without a tag).
fn permission_problems(workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if block(workflow, "permissions") != ["contents: read"] {
        problems.push("the top-level `permissions` are not exactly `contents: read`".to_owned());
    }
    form_problems(workflow, &mut problems);
    job_problems(workflow, &mut problems);
    let lines: Vec<&str> = workflow.lines().map(code).collect();
    for forbidden in [
        "secrets",
        "gh release",
        "gh api",
        "cargo publish",
        "git push",
        "environment:",
        "pull_request_target",
        "write-all",
    ] {
        if lines.iter().any(|l| l.contains(forbidden)) {
            problems.push(format!("`{forbidden}` in the release workflow"));
        }
    }
    problems
}

/// The part of [`permission_problems`] that reads every line for a form the other parts do not read: permissions
/// outside a block, an anchor or an alias, a checkout that keeps its token.
fn form_problems(workflow: &str, problems: &mut Vec<String>) {
    let mut checkouts = 0;
    let mut kept = 0;
    for line in workflow.lines().map(code) {
        let text = line.trim().trim_start_matches("- ");
        let depth = line.len() - line.trim_start().len();
        if text.starts_with("permissions") && (text != "permissions:" || (depth != 0 && depth != 4))
        {
            problems.push(format!(
                "`{text}`: permissions are a block of the workflow or of a job"
            ));
        }
        if text.contains("<<:")
            || text
                .split_once(": ")
                .is_some_and(|(_, value)| value.starts_with('&') || value.starts_with('*'))
            || text.starts_with('*')
            || text.starts_with('&')
        {
            problems.push(format!("`{text}`: a YAML anchor or alias"));
        }
        checkouts += usize::from(text.starts_with("uses: actions/checkout@"));
        kept += usize::from(text == "persist-credentials: false");
    }
    if checkouts != kept {
        problems.push(format!(
            "{checkouts} checkouts and {kept} `persist-credentials: false`"
        ));
    }
}

/// The part of [`permission_problems`] that reads the jobs.
fn job_problems(workflow: &str, problems: &mut Vec<String>) {
    let token = |l: &str| {
        ["github.token", "GITHUB_TOKEN", "GH_TOKEN"]
            .iter()
            .any(|t| l.contains(t))
    };
    if workflow
        .lines()
        .map(code)
        .take_while(|l| l.trim_end() != "jobs:")
        .any(token)
    {
        problems.push("the token is named outside the jobs".to_owned());
    }
    for (name, lines) in jobs(workflow) {
        let permissions = job_block(&lines, "permissions");
        let Some(Privileged {
            permissions: allowed,
            condition,
            needs,
            actions,
            ..
        }) = PRIVILEGED.iter().find(|p| p.job == name)
        else {
            if permissions.is_some() {
                problems.push(format!("the job `{name}` has `permissions` of its own"));
            }
            if lines.iter().copied().any(token) {
                problems.push(format!("the job `{name}` names the token"));
            }
            continue;
        };
        if permissions.as_deref() != Some(*allowed) {
            problems.push(format!(
                "the job `{name}` has the permissions {permissions:?}, not {allowed:?}"
            ));
        }
        if job_value(&lines, "if") != Some(*condition) {
            problems.push(format!("the job `{name}` does not run `if: {condition}`"));
        }
        if job_value(&lines, "needs") != Some(*needs) {
            problems.push(format!("the job `{name}` does not have `needs: {needs}`"));
        }
        for line in &lines {
            let step = line.trim().trim_start_matches("- ");
            if step.strip_prefix("uses: ").is_some_and(|action| {
                !actions.contains(&action.split('@').next().unwrap_or_default())
            }) {
                problems.push(format!(
                    "the job `{name}` runs `{step}`, not one of {actions:?}"
                ));
            }
            // A key of the job itself: four spaces deep.
            if let Some(key) = line
                .strip_prefix("    ")
                .filter(|l| !l.starts_with(' '))
                .and_then(|l| l.split(':').next())
                && !PRIVILEGED_KEYS.contains(&key)
            {
                problems.push(format!("the job `{name}` has the key `{key}`"));
            }
        }
        if name != "release" && lines.iter().copied().any(token) {
            problems.push(format!("the job `{name}` names the token"));
        }
    }
}

#[test]
fn only_the_sign_job_has_an_identity_and_only_the_release_job_on_a_tag_writes() {
    let workflow = read(WORKFLOW);
    assert_eq!(permission_problems(&workflow), Vec::<String>::new());
    // The two jobs with more than a reading token, line for line: nothing runs in them that is not written here.
    assert_eq!(job_text(&workflow, "sign"), SIGN_JOB, "{WORKFLOW}: `sign`");
    assert_eq!(
        job_text(&workflow, "release"),
        RELEASE_JOB,
        "{WORKFLOW}: `release`"
    );
    // Each job runs its commands of the script, and no other job signs or publishes.
    let expected: [(&str, &[&str]); 6] = [
        // `notes` in the first job: the notes a tag would publish are read by every run, before anything is built.
        ("version", &["version", "notes", "signing"]),
        ("build", &["package", "bare-windows"]),
        ("macos-install", &["macos-install"]),
        ("archives", &["verify", "checksums", "verify-checksums"]),
        // `identity` for the run's summary; `publish` without a tag only prints what a tag would run.
        (
            "sign",
            &[
                "cosign-install",
                "sign",
                "verify-release",
                "identity",
                "publish",
            ],
        ),
        ("release", &["cosign-install", "publish"]),
    ];
    let call = format!("bash {SCRIPT} ");
    let all = jobs(&workflow);
    let names: Vec<&str> = all.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        expected.map(|(name, _)| name),
        "{WORKFLOW}: the jobs"
    );
    for ((name, lines), (_, commands)) in all.iter().zip(expected) {
        let mut run = Vec::new();
        for line in lines {
            for (at, found) in line.match_indices(call.as_str()) {
                let rest = line.get(at + found.len()..).unwrap_or_default();
                run.push(rest.split([' ', ')', '"']).next().unwrap_or_default());
            }
        }
        assert_eq!(
            run, commands,
            "{WORKFLOW}: the script's commands in the job `{name}`"
        );
    }
    let sign = &all.iter().find(|(name, _)| *name == "sign").unwrap().1;
    let plan = sign
        .iter()
        .position(|l| l.contains(&format!("bash {SCRIPT} publish")))
        .unwrap();
    assert_eq!(
        sign[plan - 1].trim(),
        "if: github.ref_type != 'tag'",
        "{WORKFLOW}: the `sign` job runs `publish` on a tag"
    );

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
fn a_job_with_more_than_its_permissions_fails() {
    let good = "name: release\n\non:\n  push:\n    tags:\n      - 'v[0-9]+.[0-9]+.[0-9]+'\n\n\
                permissions:\n  contents: read # only reads\n\njobs:\n  version:\n    runs-on: ubuntu-24.04\n    \
                steps:\n      # gh release create would publish\n      - run: bash scripts/dist.sh version\n\n  \
                sign:\n    needs: [version, archives]\n    if: needs.version.outputs.sign == 'true'\n    \
                runs-on: ubuntu-24.04\n    permissions:\n      contents: read\n      id-token: write # the identity\n    \
                steps:\n      - uses: actions/checkout@0123 # v1.0.0\n        with:\n          \
                persist-credentials: false\n      - run: bash scripts/dist.sh sign\n\n  \
                release:\n    needs: sign\n    if: github.event_name == 'push' && github.ref_type == 'tag'\n    \
                runs-on: ubuntu-24.04\n    permissions:\n      contents: write\n    steps:\n      \
                - name: Publish\n        env:\n          GH_TOKEN: ${{ github.token }}\n        \
                run: bash scripts/dist.sh publish\n";
    assert_eq!(permission_problems(good), Vec::<String>::new());
    let names: Vec<&str> = jobs(good).iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["version", "sign", "release"]);
    for bad in [
        // The token of every job.
        good.replace("contents: read # only reads", "contents: write"),
        good.replace("  contents: read # only reads", "  contents: read\n  id-token: write"),
        good.replace("permissions:\n  contents: read # only reads\n\n", ""),
        good.replace("jobs:\n", "env:\n  GH_TOKEN: ${{ github.token }}\n\njobs:\n"),
        // A job that only builds or checks.
        good.replace(
            "  version:\n    runs-on:",
            "  version:\n    permissions:\n      contents: read\n    runs-on:",
        ),
        good.replace(
            "  version:\n    runs-on:",
            "  version:\n    permissions:\n      id-token: write\n    runs-on:",
        ),
        good.replace(
            "- run: bash scripts/dist.sh version",
            "- run: bash scripts/dist.sh version\n        env:\n          GH_TOKEN: ${{ github.token }}",
        ),
        // `sign`: more than the identity, on every run, before the archives are checked, with another's action,
        // with the token.
        good.replace("      id-token: write # the identity\n", "      id-token: write\n      contents: write\n"),
        good.replace("      contents: read\n      id-token: write # the identity\n", "      contents: write\n      id-token: write\n"),
        good.replace("    if: needs.version.outputs.sign == 'true'\n", ""),
        good.replace("needs.version.outputs.sign == 'true'", "always()"),
        good.replace("needs: [version, archives]", "needs: version"),
        good.replace("actions/checkout@0123", "sigstore/cosign-installer@0123"),
        // An action of `actions/` that is not on the job's list, and one that runs a script with the job's token.
        good.replace(
            "      - run: bash scripts/dist.sh sign\n",
            "      - uses: actions/github-script@0123 # v1.0.0\n      - run: bash scripts/dist.sh sign\n",
        ),
        good.replace(
            "      - name: Publish\n",
            "      - uses: actions/upload-artifact@0123 # v1.0.0\n      - name: Publish\n",
        ),
        // A checkout that leaves the token in the repository's configuration.
        good.replace("        with:\n          persist-credentials: false\n", ""),
        good.replace("persist-credentials: false", "persist-credentials: true"),
        // Permissions in a form the checks above do not read: on one line, as a word, through an alias.
        good.replace(
            "  version:\n    runs-on:",
            "  version:\n    permissions: { contents: write }\n    runs-on:",
        ),
        good.replace(
            "  version:\n    runs-on:",
            "  version:\n    permissions: write-all\n    runs-on:",
        ),
        good.replace(
            "  version:\n    runs-on:",
            "  version:\n    permissions: read-all\n    runs-on:",
        ),
        good.replace(
            "  version:\n    runs-on:",
            "  version:\n    <<: *writer\n    runs-on:",
        ),
        good.replace("    permissions:\n      contents: write\n", "    permissions: &writer\n      contents: write\n"),
        good.replace("    permissions:\n      contents: write\n", "    permissions: *writer\n"),
        // A job with the identity or the writing token that runs somewhere else, or with something else.
        good.replace("    needs: sign\n", "    needs: sign\n    container: example.invalid/image\n"),
        good.replace("    needs: sign\n", "    needs: sign\n    services:\n      helper:\n        image: example.invalid/image\n"),
        good.replace("    needs: sign\n", "    needs: sign\n    env:\n      DIST_DIR: elsewhere\n"),
        good.replace("    needs: [version, archives]\n", "    needs: [version, archives]\n    strategy:\n      matrix:\n        n: [1, 2]\n"),
        good.replace("    needs: [version, archives]\n", "    needs: [version, archives]\n    defaults:\n      run:\n        shell: sh\n"),
        good.replace("    needs: sign\n", "    needs: sign\n    secrets: inherit\n"),
        good.replace(
            "      - run: bash scripts/dist.sh sign\n",
            "      - run: bash scripts/dist.sh sign\n        env:\n          GH_TOKEN: ${{ github.token }}\n",
        ),
        // `release`: without a tag, on a pull request, with an identity, before the signatures.
        good.replace("    if: github.event_name == 'push' && github.ref_type == 'tag'\n", ""),
        good.replace("github.event_name == 'push' && github.ref_type == 'tag'", "github.event_name == 'push'"),
        good.replace("github.event_name == 'push' && github.ref_type == 'tag'", "github.event_name != 'pull_request'"),
        good.replace("      contents: write\n", "      contents: write\n      id-token: write\n"),
        good.replace("    needs: sign\n", "    needs: version\n"),
        good.replace("      - name: Publish\n", "      - uses: softprops/action-gh-release@0123 # v1.0.0\n      - name: Publish\n"),
        // Publishing without the script, a secret, an environment.
        good.replace("bash scripts/dist.sh publish", "gh release create v1"),
        good.replace("bash scripts/dist.sh publish", "cargo publish --workspace"),
        good.replace("bash scripts/dist.sh sign", "echo ${{ secrets.CARGO_TOKEN }}"),
        good.replace("    needs: sign\n", "    needs: sign\n    environment: release\n"),
        good.replace("  push:\n", "  pull_request_target:\n  push:\n"),
    ] {
        assert_ne!(bad, good);
        assert!(!permission_problems(&bad).is_empty(), "{bad}");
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

// --- Checksums, signatures and the GitHub Release (ROADMAP 10.5.4) ---

/// A fresh directory for a test that runs the script on files, named after the test and this process.
#[cfg(unix)]
fn scratch(test: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("persia-xtask-dist-{test}-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// What a run of the script left: its exit code, standard output and standard error.
#[cfg(unix)]
fn outcome(out: std::process::Output) -> (Option<i32>, String, String) {
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// The names `scripts/dist.sh <command>` prints, one per line.
#[cfg(unix)]
pub(super) fn listed(command: &str) -> Vec<String> {
    let (code, stdout, stderr) = outcome(dist(&[command], None));
    assert_eq!(code, Some(0), "{command}: {stderr}");
    stdout.lines().map(str::to_owned).collect()
}

#[cfg(unix)]
#[test]
fn a_release_is_the_archives_the_checksum_file_and_a_signature_of_each() {
    let names = listed("names");
    let assets = listed("assets");
    let mut expected = names.clone();
    expected.push("SHA256SUMS".to_owned());
    for name in names.iter().map(String::as_str).chain(["SHA256SUMS"]) {
        expected.push(format!("{name}.sigstore.json"));
    }
    assert_eq!(expected.len(), 22);
    assert_eq!(assets, expected);
}

/// The checksum half of the [T] of ROADMAP 10.5.4, on ten files under the archives' names (the script hashes them
/// and does not open them): the file `checksums` writes matches them, and a changed byte, a missing or foreign file
/// and a line that is not theirs each fail `verify-checksums`.
#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)] // one directory, taken through every state in order
fn the_checksum_file_matches_the_archives_and_a_changed_byte_fails() {
    let dir = scratch("checksums");
    let path = dir.to_str().unwrap();
    let names = listed("names");
    for (i, name) in names.iter().enumerate() {
        std::fs::write(dir.join(name), format!("archive {i}\n").repeat(100)).unwrap();
    }
    let run = |command: &str| outcome(dist(&[command, path], None));
    let refused = |command: &str, why: &str, needle: &str| {
        let (code, stdout, stderr) = run(command);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{why}: {stderr}");
        assert!(stderr.starts_with("dist: "), "{why}: {stderr}");
        assert!(stderr.contains(needle), "{why}: {stderr}");
    };
    refused(
        "verify-checksums",
        "no checksum file yet",
        "does not hold exactly the archives and SHA256SUMS",
    );

    // The file is written beside the directory first: where that cannot be done, the command fails and writes
    // nothing in the directory.
    let beside = dir.with_file_name(format!(
        "{}.SHA256SUMS",
        dir.file_name().unwrap().to_string_lossy()
    ));
    std::fs::create_dir(&beside).unwrap();
    let (code, stdout, stderr) = run("checksums");
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.contains("dist: could not hash the archives of"),
        "{stderr}"
    );
    assert!(!dir.join("SHA256SUMS").exists());
    std::fs::remove_dir(&beside).unwrap();

    let (code, stdout, stderr) = run("checksums");
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(
        stdout,
        format!("dist: {path}/SHA256SUMS lists 10 archives\n")
    );
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    let mut sorted: Vec<&str> = names.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let lines: Vec<(&str, &str)> = sums.lines().map(|l| l.split_once("  ").unwrap()).collect();
    assert_eq!(
        lines.iter().map(|(_, name)| *name).collect::<Vec<_>>(),
        sorted
    );
    for (sum, _) in &lines {
        assert!(
            sum.len() == 64 && sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{sum}"
        );
    }
    let sums_of: BTreeSet<&str> = lines.iter().map(|(sum, _)| *sum).collect();
    assert_eq!(sums_of.len(), 10, "ten contents, ten checksums");
    assert!(sums.ends_with('\n') && !sums.contains('\r'));
    // The only file the command adds.
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 11);
    assert_eq!(
        std::fs::read_dir(dir.parent().unwrap())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{}.", dir.file_name().unwrap().to_string_lossy()))
            })
            .count(),
        0
    );

    let (code, stdout, stderr) = run("verify-checksums");
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(
        stdout,
        format!(
            "dist: {path}/SHA256SUMS matches the 10 archives, and none with one byte changed\n"
        )
    );
    // Once written, the directory is no longer "exactly the archives": neither command reads a checksum file as one.
    refused(
        "checksums",
        "a second run",
        "does not hold exactly the archives of",
    );
    refused(
        "verify",
        "the checksum file among the archives",
        "does not hold exactly the archives of",
    );

    // One byte of one archive, any of them, the size unchanged.
    for name in [&names[0], &names[9], &names[4]] {
        let original = std::fs::read(dir.join(name)).unwrap();
        for at in [0, original.len() / 2, original.len() - 1] {
            let mut changed = original.clone();
            changed[at] ^= 0x01;
            std::fs::write(dir.join(name), &changed).unwrap();
            refused(
                "verify-checksums",
                "one byte changed",
                "an archive does not match SHA256SUMS",
            );
        }
        std::fs::write(dir.join(name), &original).unwrap();
    }
    assert_eq!(run("verify-checksums").0, Some(0));

    // A checksum file that is not one line for each archive: a line less, a line more, the lines in another order,
    // a path in place of a name, another checksum.
    let rewritten = |why: &str, text: String, needle: &str| {
        std::fs::write(dir.join("SHA256SUMS"), text).unwrap();
        refused("verify-checksums", why, needle);
    };
    let not_the_lines = "is not one `<sha256>  <archive>` line for each archive";
    let all: Vec<&str> = sums.lines().collect();
    rewritten("a line less", all[1..].join("\n") + "\n", not_the_lines);
    rewritten("a line twice", format!("{sums}{}\n", all[0]), not_the_lines);
    rewritten(
        "a line of another file",
        format!("{sums}{}  README\n", "0".repeat(64)),
        not_the_lines,
    );
    let mut reversed = all.clone();
    reversed.reverse();
    rewritten("another order", reversed.join("\n") + "\n", not_the_lines);
    rewritten(
        "a path",
        sums.replacen("  persia", "  ./persia", 1),
        not_the_lines,
    );
    rewritten("an empty file", String::new(), not_the_lines);
    let (first, _) = lines[0];
    let other = if first.starts_with('0') { "1" } else { "0" };
    rewritten(
        "another checksum",
        sums.replacen(
            first,
            &format!("{other}{}", first.get(1..).unwrap_or_default()),
            1,
        ),
        "an archive does not match SHA256SUMS",
    );
    std::fs::write(dir.join("SHA256SUMS"), &sums).unwrap();
    assert_eq!(run("verify-checksums").0, Some(0));

    // A tool that passes any file fails the run: the copies with one byte changed are what it is asked about.
    let blind = blind_sha256sum("checksums-blind");
    let tools = format!("{}:{}", blind.display(), std::env::var("PATH").unwrap());
    let (code, _, stderr) = outcome(dist_with(
        &["verify-checksums", path],
        &[("PATH", &tools)],
        "",
    ));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "{} with one byte changed still matches SHA256SUMS",
            names[0]
        )),
        "{stderr}"
    );
    std::fs::remove_dir_all(blind).unwrap();

    // The set of files: a foreign one, a missing archive.
    std::fs::write(dir.join("notes.md"), "").unwrap();
    refused(
        "verify-checksums",
        "a foreign file",
        "does not hold exactly the archives and SHA256SUMS",
    );
    std::fs::remove_file(dir.join("notes.md")).unwrap();
    std::fs::remove_file(dir.join(&names[3])).unwrap();
    refused(
        "verify-checksums",
        "an archive less",
        "does not hold exactly the archives and SHA256SUMS",
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Signing and publishing happen in the workflow alone. Here: `sign` stops without the job's identity token,
/// `verify-release` and `publish` without the twenty-two files, `verify-release` without a ref to check against, and
/// `publish` without a tag prints what it would run and runs no `gh`.
#[cfg(unix)]
#[test]
fn signing_and_publishing_stop_outside_their_jobs() {
    let dir = scratch("release");
    let path = dir.to_str().unwrap();
    for (i, name) in listed("names").iter().enumerate() {
        std::fs::write(dir.join(name), format!("archive {i}\n")).unwrap();
    }
    // A `gh` and a `cosign` that record that they ran, first on the PATH: none of the commands below may reach one.
    let bin = scratch("release-bin");
    let ran = bin.join("ran");
    for tool in ["gh", "cosign"] {
        use std::os::unix::fs::PermissionsExt as _;
        let file = bin.join(tool);
        std::fs::write(
            &file,
            format!("#!/bin/sh\necho \"{tool} $*\" >> '{}'\n", ran.display()),
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let tools = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |command: &str, env: &[(&str, &str)]| {
        let mut env = env.to_vec();
        env.push(("PATH", &tools));
        outcome(dist_with(&[command, path], &env, ""))
    };
    let refused = |command: &str, env: &[(&str, &str)], needle: &str| {
        let (code, stdout, stderr) = run(command, env);
        assert_eq!(
            (code, stdout.as_str()),
            (Some(1), ""),
            "{command} {env:?}: {stderr}"
        );
        assert!(stderr.starts_with("dist: "), "{command}: {stderr}");
        assert!(stderr.contains(needle), "{command} {env:?}: {stderr}");
    };
    let version = workspace_version();
    let tag = format!("v{version}");
    let on_tag = [
        ("GITHUB_REF_TYPE", "tag"),
        ("GITHUB_REF_NAME", tag.as_str()),
    ];

    refused(
        "sign",
        &[],
        "does not hold exactly the archives and SHA256SUMS",
    );
    assert_eq!(run("checksums", &[]).0, Some(0));
    refused("sign", &[], "no identity token to sign with");
    refused("sign", &on_tag, "no identity token to sign with");
    for command in ["verify-release", "publish"] {
        refused(command, &[], "does not hold exactly the assets of");
        refused(command, &on_tag, "does not hold exactly the assets of");
    }
    for name in listed("assets") {
        if name.ends_with(".sigstore.json") {
            std::fs::write(dir.join(name), "{}\n").unwrap();
        }
    }
    refused("verify-release", &[], "no GITHUB_REF");
    // An archive changed after the checksums were written is refused before any signature is looked at.
    let first = dir.join(&listed("names")[0]);
    let original = std::fs::read(&first).unwrap();
    std::fs::write(&first, "another archive\n").unwrap();
    refused(
        "verify-release",
        &[("GITHUB_REF", "refs/pull/1/merge")],
        "an archive does not match SHA256SUMS",
    );
    std::fs::write(&first, original).unwrap();

    // Without a tag `publish` prints the command of the tag and the notes it would publish, and stops.
    let (code, stdout, stderr) = run("publish", &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.starts_with("dist: a dry run publishes nothing."),
        "{stdout}"
    );
    let command =
        format!("  gh release create {tag} --verify-tag --draft --title {tag} --notes-file ");
    assert!(stdout.contains(&command), "{stdout}");
    assert!(stdout.contains("<the 22 assets>"), "{stdout}");
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&bin).unwrap();
}

/// A directory with a `sha256sum` that passes whatever it is asked to check, to put first on the PATH.
#[cfg(unix)]
fn blind_sha256sum(test: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch(test);
    let tool = dir.join("sha256sum");
    std::fs::write(&tool, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// A `cosign` for the tests, which cannot have the real one (it signs with GitHub's identity token and writes to a
/// public log). It takes the two calls of the script and no other arguments: `sign-blob` writes a "bundle" that
/// holds a checksum of the file and the identity `FAKE_IDENTITY`, and `verify-blob` passes when the bundle is that
/// file's and names the identity asked for. With `FAKE_BLIND` set it does not look at the file.
#[cfg(unix)]
const FAKE_COSIGN: &str = r#"#!/bin/sh
case "$1" in
    sign-blob)
        [ "$#" = 5 ] && [ "$2" = --yes ] && [ "$3" = --bundle ] || exit 64
        printf '%s|%s\n' "$(cksum < "$5")" "$FAKE_IDENTITY" > "$4"
        ;;
    verify-blob)
        [ "$#" = 8 ] && [ "$3" = --bundle ] && [ "$5" = --certificate-identity ] \
            && [ "$7" = --certificate-oidc-issuer ] && [ "$8" = https://token.actions.githubusercontent.com ] \
            || exit 64
        if [ -n "${FAKE_BLIND:-}" ]; then
            [ "$(sed 's/^[^|]*|//' "$4")" = "$6" ] || exit 1
        else
            [ "$(cat "$4")" = "$(cksum < "$2")|$6" ] || { echo "Error: the signature is not this file's" >&2; exit 1; }
        fi
        echo "Verified OK" >&2
        ;;
    *) exit 64 ;;
esac
"#;

/// The list of releases `publish` asks for (drafts included), as the stand-in `gh` logs it.
#[cfg(unix)]
const LIST: &str = "repos/{owner}/{repo}/releases?per_page=100";

/// A `gh` for the tests, which publish nothing: it records each call in the directory `FAKE_GH` (`log`, and the
/// arguments of `release create` and `release edit`), keeps the files `release create` is given as the draft, and
/// hands them back to `release download`. `release view` finds a draft once there is one, and `release create`
/// does not refuse a second (as the real one is understood to behave: the script must ask first). The list of
/// releases (`api`, the one command the script may send) holds an older tag, the lines of `FAKE_LISTED`, and the
/// draft's tag once there is one. With `FAKE_DAMAGE` set, that file of the draft is not what was uploaded; with
/// `FAKE_OUTAGE` set, `release view` fails without an answer, and with `FAKE_LIST_OUTAGE` the list does; with
/// `FAKE_NOT_FOUND` set, `release view` says `release not found` even when there is a draft, as gh does when its own
/// question about drafts fails (ROADMAP 10.5.26).
#[cfg(unix)]
const FAKE_GH: &str = r#"#!/bin/sh
echo "$1 $2 $3" >> "$FAKE_GH/log"
case "$1 $2" in
    "release view")
        if [ -n "${FAKE_OUTAGE:-}" ]; then echo "HTTP 502: Bad Gateway" >&2; exit 1; fi
        if [ -n "${FAKE_NOT_FOUND:-}" ]; then echo "release not found" >&2; exit 1; fi
        [ -d "$FAKE_GH/draft" ] || { echo "release not found" >&2; exit 1; }
        ;;
    "api --paginate")
        [ "$*" = "api --paginate repos/{owner}/{repo}/releases?per_page=100 --jq .[].tag_name" ] || exit 64
        if [ -n "${FAKE_LIST_OUTAGE:-}" ]; then echo "HTTP 502: Bad Gateway" >&2; exit 1; fi
        echo v0.0.0-older
        if [ -n "${FAKE_LISTED:-}" ]; then printf '%s\n' "$FAKE_LISTED"; fi
        if [ -d "$FAKE_GH/draft" ]; then sed -n 3p "$FAKE_GH/create"; fi
        ;;
    "release create")
        mkdir -p "$FAKE_GH/draft"
        printf '%s\n' "$@" > "$FAKE_GH/create"
        notes=
        for arg in "$@"; do
            if [ -n "$notes" ]; then
                cp "$arg" "$FAKE_GH/notes"
                notes=
            elif [ "$arg" = --notes-file ]; then
                notes=next
            elif [ -f "$arg" ]; then
                cp "$arg" "$FAKE_GH/draft/"
            fi
        done
        if [ -n "${FAKE_DAMAGE:-}" ]; then echo damaged >> "$FAKE_GH/draft/$FAKE_DAMAGE"; fi
        ;;
    "release download")
        [ "$#" = 5 ] && [ "$4" = --dir ] || exit 64
        cp "$FAKE_GH/draft/"* "$5/"
        ;;
    "release edit") printf '%s\n' "$@" > "$FAKE_GH/edit" ;;
    *) exit 64 ;;
esac
"#;

/// A tree of its own for a copy of the script: `scripts/dist.sh` and a `Cargo.toml` with `version` and, when one
/// is given, `repository`. The script then works for that version, which need not be the workspace's own.
#[cfg(unix)]
fn script_tree(test: &str, version: &str, repository: Option<&str>) -> std::path::PathBuf {
    let tree = scratch(test);
    std::fs::create_dir(tree.join("scripts")).unwrap();
    std::fs::copy(root().join(SCRIPT), tree.join(SCRIPT)).unwrap();
    let repository = repository.map_or(String::new(), |r| format!("repository = \"{r}\"\n"));
    std::fs::write(
        tree.join("Cargo.toml"),
        format!("[workspace.package]\nversion = \"{version}\"\n{repository}"),
    )
    .unwrap();
    tree
}

/// What the workspace's version shows only while it has a `-` (it was `0.0.0` before the first release, and a later
/// one may have none): a version with a `-` is published as a pre-release, from its own section of the changelog,
/// under its own names and identity. Run on a copy of the script in a tree whose version is `0.1.0-alpha`, with the
/// stand-ins for `cosign` and `gh`.
#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)] // one tree, taken from its archives to its published release
fn a_pre_release_version_is_published_as_a_pre_release_from_its_own_section() {
    use std::os::unix::fs::PermissionsExt as _;
    let repository = "https://github.com/owner/persia";
    let tree = script_tree("prerelease", "0.1.0-alpha", Some(repository));
    let tag = "v0.1.0-alpha";
    let section = "The format is unstable.\n\n### Added\n- The first release.";
    std::fs::write(
        tree.join("CHANGELOG.md"),
        format!(
            "# Changelog\n\n## [Unreleased]\n\n### Added\n- Not released.\n\n## [0.1.0-alpha] - 2026-12-12\n\n\
             {section}\n"
        ),
    )
    .unwrap();
    let dir = tree.join("target/dist");
    std::fs::create_dir_all(&dir).unwrap();
    let bin = scratch("prerelease-bin");
    for (tool, text) in [("cosign", FAKE_COSIGN), ("gh", FAKE_GH)] {
        std::fs::write(bin.join(tool), text).unwrap();
        std::fs::set_permissions(bin.join(tool), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let gh = scratch("prerelease-gh");
    let tools = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |args: &[&str], env: &[(&str, &str)]| {
        let mut env = env.to_vec();
        env.push(("PATH", &tools));
        env.push(("FAKE_GH", gh.to_str().unwrap()));
        outcome(dist_at(&tree.join(SCRIPT), args, &env, ""))
    };
    let lines = |command: &str| -> Vec<String> {
        let (code, stdout, stderr) = run(&[command], &[]);
        assert_eq!(code, Some(0), "{command}: {stderr}");
        stdout.lines().map(str::to_owned).collect()
    };
    let names = lines("names");
    let assets = lines("assets");
    assert_eq!(
        names[0],
        "persia-v0.1.0-alpha-x86_64-unknown-linux-gnu.tar.gz"
    );
    for (i, name) in names.iter().enumerate() {
        std::fs::write(dir.join(name), format!("archive {i}\n")).unwrap();
    }
    let on_tag = [("GITHUB_REF_TYPE", "tag"), ("GITHUB_REF_NAME", tag)];
    let released = format!("{repository}/{WORKFLOW}@refs/tags/{tag}");
    assert_eq!(
        run(&["identity"], &on_tag),
        (Some(0), format!("{released}\n"), String::new())
    );

    // The directory given with a last `/`: the checksum file is written in it all the same, and nothing beside it.
    let (code, stdout, stderr) = run(&["checksums", "target/dist/"], &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    let mut held: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    held.sort_unstable();
    let mut want: Vec<String> = names.clone();
    want.push("SHA256SUMS".to_owned());
    want.sort_unstable();
    assert_eq!(held, want);
    assert_eq!(std::fs::read_dir(tree.join("target")).unwrap().count(), 1);

    let mut signing = on_tag.to_vec();
    signing.extend([
        ("ACTIONS_ID_TOKEN_REQUEST_URL", "https://example.invalid/"),
        ("FAKE_IDENTITY", released.as_str()),
    ]);
    assert_eq!(run(&["sign"], &signing).0, Some(0));

    // Without the tag: the command of the tag, marked as a pre-release, and the head of the version's own notes.
    let (code, stdout, stderr) = run(&["publish"], &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "  gh release create {tag} --verify-tag --draft --title {tag} --notes-file "
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(" --prerelease <the 22 assets>\n"),
        "{stdout}"
    );
    assert!(stdout.contains("\nThe format is unstable.\n"), "{stdout}");
    assert!(!stdout.contains("Not released"), "{stdout}");
    assert!(!gh.join("log").exists());

    // On the tag.
    let (code, stdout, stderr) = run(&["publish"], &on_tag);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.ends_with(&format!("dist: published {tag} with 22 assets\n")),
        "{stdout}"
    );
    let created = std::fs::read_to_string(gh.join("create")).unwrap();
    let created: Vec<&str> = created.lines().collect();
    assert_eq!(
        created[..8],
        [
            "release",
            "create",
            tag,
            "--verify-tag",
            "--draft",
            "--title",
            tag,
            "--notes-file"
        ]
    );
    assert_eq!(created[9], "--prerelease");
    let files: Vec<String> = assets
        .iter()
        .map(|name| format!("target/dist/{name}"))
        .collect();
    assert_eq!(created[10..], files[..]);
    assert_eq!(
        std::fs::read_to_string(gh.join("notes")).unwrap().trim(),
        section
    );
    assert_eq!(
        std::fs::read_to_string(gh.join("log")).unwrap(),
        format!(
            "release view {tag}\napi --paginate {LIST}\nrelease create {tag}\nrelease download {tag}\nrelease edit {tag}\n"
        )
    );

    // A tree whose manifest names no repository has no identity: the failure is the command's, not a line of it.
    let bare = script_tree("no-repository", "1.2.3", None);
    let (code, stdout, stderr) = outcome(dist_at(
        &bare.join(SCRIPT),
        &["identity"],
        &[("GITHUB_REF", "refs/pull/1/merge")],
        "",
    ));
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(stderr.contains("expected one `repository = "), "{stderr}");
    for dir in [&tree, &bin, &gh, &bare] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// The signed half of the [T] of ROADMAP 10.5.4 and the tag's path, as far as they can run without GitHub: with the
/// fakes above in place of `cosign` and `gh`. It shows what the script does with their answers (which file is
/// checked against which signature and identity, that a signature that does not verify and a changed file that does
/// both stop it, and that a draft is published only after its download was compared and checked); what cosign,
/// Sigstore and GitHub answer is shown by the workflow's dry run and, for the Release, by the first tag.
#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)] // one release directory, taken through every state in order
fn a_release_is_checked_against_its_signatures_and_published_only_as_a_checked_draft() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch("signed");
    let path = dir.to_str().unwrap();
    let names = listed("names");
    let assets = listed("assets");
    for (i, name) in names.iter().enumerate() {
        std::fs::write(dir.join(name), format!("archive {i}\n").repeat(50)).unwrap();
    }
    let bin = scratch("signed-bin");
    for (tool, text) in [("cosign", FAKE_COSIGN), ("gh", FAKE_GH)] {
        std::fs::write(bin.join(tool), text).unwrap();
        std::fs::set_permissions(bin.join(tool), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let gh = scratch("signed-gh");
    let tools = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |args: &[&str], env: &[(&str, &str)]| {
        let mut env = env.to_vec();
        env.push(("PATH", &tools));
        env.push(("FAKE_GH", gh.to_str().unwrap()));
        outcome(dist_with(args, &env, ""))
    };
    let refused = |args: &[&str], env: &[(&str, &str)], needle: &str| {
        let (code, _, stderr) = run(args, env);
        assert_eq!(code, Some(1), "{args:?} {env:?}: {stderr}");
        assert!(stderr.starts_with("dist: "), "{args:?}: {stderr}");
        assert!(stderr.contains(needle), "{args:?} {env:?}: {stderr}");
    };
    let version = workspace_version();
    let tag = format!("v{version}");
    let pull = ("GITHUB_REF", "refs/pull/7/merge");
    let token = ("ACTIONS_ID_TOKEN_REQUEST_URL", "https://example.invalid/");
    let on_tag = [
        ("GITHUB_REF_TYPE", "tag"),
        ("GITHUB_REF_NAME", tag.as_str()),
    ];
    let identity = |env: &[(&str, &str)]| run(&["identity"], env).1.trim().to_owned();
    let signer = identity(&[pull]);
    let released = identity(&on_tag);
    assert!(signer.ends_with("@refs/pull/7/merge"), "{signer}");
    assert!(
        released.ends_with(&format!("@refs/tags/{tag}")),
        "{released}"
    );
    let bundles = || -> Vec<std::path::PathBuf> {
        assets
            .iter()
            .filter(|name| name.ends_with(".sigstore.json"))
            .map(|name| dir.join(name))
            .collect()
    };
    let sign = |env: &[(&str, &str)], who: &str| {
        for bundle in bundles() {
            if bundle.exists() {
                std::fs::remove_file(bundle).unwrap();
            }
        }
        let mut env = env.to_vec();
        env.extend([token, ("FAKE_IDENTITY", who)]);
        let (code, stdout, stderr) = run(&["sign", path], &env);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        let lines: Vec<String> = names
            .iter()
            .map(String::as_str)
            .chain(["SHA256SUMS"])
            .map(|n| format!("dist: signed {n}"))
            .collect();
        assert_eq!(stdout.lines().collect::<Vec<_>>(), lines);
    };

    // A dry run: signed as the pull request's ref, and checked for it.
    assert_eq!(run(&["checksums", path], &[]).0, Some(0));
    sign(&[pull], &signer);
    let mut held: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    held.sort_unstable();
    let mut sorted = assets.clone();
    sorted.sort_unstable();
    assert_eq!(held, sorted, "the twenty-two files, and no other");
    let checked = format!(
        "dist: 10 archives and SHA256SUMS are signed by {signer}\n\
         dist: no archive with one byte changed passes its checksum or its signature, and no changed SHA256SUMS \
         its signature\n"
    );
    assert_eq!(
        run(&["verify-release", path], &[pull]),
        (Some(0), checked, String::new())
    );

    // Signed by another run, or by this one and asked for as a release's: the ref of a run does not name a release.
    let not_verified = "its signature does not verify for";
    refused(
        &["verify-release", path],
        &[("GITHUB_REF", "refs/pull/8/merge")],
        &format!("{}: {not_verified}", names[0]),
    );
    let mut tagged_run = on_tag.to_vec();
    tagged_run.push(pull);
    refused(
        &["verify-release", path],
        &tagged_run,
        &format!("{}: {not_verified} {released}", names[0]),
    );
    // A signature of another file: an archive's, then the checksum file's.
    let swap = |a: &str, b: &str| {
        let (a, b) = (
            dir.join(format!("{a}.sigstore.json")),
            dir.join(format!("{b}.sigstore.json")),
        );
        let held = std::fs::read(&a).unwrap();
        std::fs::copy(&b, &a).unwrap();
        std::fs::write(&b, held).unwrap();
    };
    swap(&names[0], &names[1]);
    refused(
        &["verify-release", path],
        &[pull],
        &format!("{}: {not_verified}", names[0]),
    );
    swap(&names[0], &names[1]);
    swap(&names[9], "SHA256SUMS");
    refused(
        &["verify-release", path],
        &[pull],
        &format!("{}: {not_verified}", names[9]),
    );
    swap(&names[9], "SHA256SUMS");
    assert_eq!(run(&["verify-release", path], &[pull]).0, Some(0));
    // The checksum file's own signature is one of the eleven.
    let of_sums = dir.join("SHA256SUMS.sigstore.json");
    let good = std::fs::read(&of_sums).unwrap();
    std::fs::write(&of_sums, "{}\n").unwrap();
    refused(
        &["verify-release", path],
        &[pull],
        &format!("SHA256SUMS: {not_verified}"),
    );
    std::fs::write(&of_sums, good).unwrap();
    // A verifier that passes a changed archive fails the run: the changed copies are what it is asked about.
    refused(
        &["verify-release", path],
        &[pull, ("FAKE_BLIND", "1")],
        &format!(
            "{} with one byte changed still verifies with its signature",
            names[0]
        ),
    );
    // And so does a checksum tool that passes one.
    let blind = blind_sha256sum("signed-blind");
    let blind_tools = format!("{}:{tools}", blind.display());
    let (code, _, stderr) = outcome(dist_with(
        &["verify-release", path],
        &[pull, ("PATH", &blind_tools)],
        "",
    ));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "{} with one byte changed still matches SHA256SUMS",
            names[0]
        )),
        "{stderr}"
    );
    std::fs::remove_dir_all(blind).unwrap();
    assert!(!gh.join("log").exists(), "no command above publishes");

    // The tag: signed as the release, and published from a changelog that has the version's section.
    sign(&on_tag, &released);
    let changelog = gh.join("CHANGELOG.md");
    let section = "### Added\n- The first release.";
    std::fs::write(
        &changelog,
        "# Changelog\n\n## [Unreleased]\n\n### Added\n- Not released.\n\n",
    )
    .unwrap();
    let publish = ["publish", path, changelog.to_str().unwrap()];
    refused(&publish, &on_tag, "has no section");
    let asked = format!("release view {tag}\n");
    assert!(
        !gh.join("log").exists(),
        "a tag without notes calls nothing"
    );
    std::fs::write(
        &changelog,
        format!(
            "# Changelog\n\n## [Unreleased]\n\n### Added\n- Not released.\n\n## [{version}] - 2026-12-12\n\n\
             {section}\n\n## [0.0.0-older] - 2026-01-01\n\n### Added\n- Older.\n"
        ),
    )
    .unwrap();

    // A question about the tag's Release that gets no answer is not "there is none": nothing is created.
    let mut outage = on_tag.to_vec();
    outage.push(("FAKE_OUTAGE", "1"));
    refused(
        &publish,
        &outage,
        &format!("could not ask whether {tag} has a Release or a draft: HTTP 502"),
    );
    assert_eq!(std::fs::read_to_string(gh.join("log")).unwrap(), asked);
    std::fs::remove_file(gh.join("log")).unwrap();
    // gh's `release not found` is not the last word: a list of the releases that cannot be had stops it too.
    let listed = format!("{asked}api --paginate {LIST}\n");
    let mut unlisted = on_tag.to_vec();
    unlisted.push(("FAKE_LIST_OUTAGE", "1"));
    refused(
        &publish,
        &unlisted,
        &format!("could not ask GitHub for the releases and drafts of {tag}: HTTP 502"),
    );
    assert_eq!(std::fs::read_to_string(gh.join("log")).unwrap(), listed);
    assert!(!gh.join("create").exists());
    std::fs::remove_file(gh.join("log")).unwrap();

    // A draft whose file is not the one uploaded stays a draft.
    let mut damaged = on_tag.to_vec();
    damaged.push(("FAKE_DAMAGE", names[3].as_str()));
    refused(
        &publish,
        &damaged,
        &format!(
            "{} of the draft is not the file that was uploaded",
            names[3]
        ),
    );
    let calls = |gh: &std::path::Path| std::fs::read_to_string(gh.join("log")).unwrap();
    let drafted = format!("{listed}release create {tag}\nrelease download {tag}\n");
    assert_eq!(calls(&gh), drafted);
    assert!(!gh.join("edit").exists());
    let created = std::fs::read_to_string(gh.join("create")).unwrap();
    // While that draft is there the job does not make a second one: it asks, and stops.
    refused(
        &publish,
        &on_tag,
        &format!("a Release or a draft of {tag} exists"),
    );
    assert_eq!(calls(&gh), format!("{drafted}{asked}"));
    // Nor when gh says `release not found` of it, as it does when its own question about drafts failed (ROADMAP
    // 10.5.26): the list holds the draft, and the job stops before `release create`.
    let mut not_found = on_tag.to_vec();
    not_found.push(("FAKE_NOT_FOUND", "1"));
    refused(
        &publish,
        &not_found,
        &format!("a Release or a draft of {tag} exists"),
    );
    assert_eq!(calls(&gh), format!("{drafted}{asked}{listed}"));
    assert_eq!(std::fs::read_to_string(gh.join("create")).unwrap(), created);
    assert!(!gh.join("edit").exists());
    // A draft signed for another identity stays a draft too: the download is checked, not only compared.
    std::fs::remove_dir_all(gh.join("draft")).unwrap();
    std::fs::remove_file(gh.join("log")).unwrap();
    sign(&[pull], &signer);
    refused(&publish, &on_tag, not_verified);
    assert_eq!(calls(&gh), drafted);
    assert!(!gh.join("edit").exists());
    std::fs::remove_dir_all(gh.join("draft")).unwrap();
    std::fs::remove_file(gh.join("log")).unwrap();
    sign(&on_tag, &released);

    // The release: a draft with the twenty-two files and the version's notes, downloaded, checked, then published.
    // Other releases, tags that only start or end like this one, and one that matches it read as a pattern (its dots
    // as any character), are not this one's.
    let pattern = tag.replace('.', "a");
    let others = format!("{tag}.1\nx{tag}\n{tag}-rc.1\n{pattern}");
    let mut released_env = on_tag.to_vec();
    released_env.push(("FAKE_LISTED", others.as_str()));
    let (code, stdout, stderr) = run(&publish, &released_env);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.ends_with(&format!("dist: published {tag} with 22 assets\n")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("are signed by {released}\n")),
        "{stdout}"
    );
    assert_eq!(calls(&gh), format!("{drafted}release edit {tag}\n"));
    let created = std::fs::read_to_string(gh.join("create")).unwrap();
    let created: Vec<&str> = created.lines().collect();
    let mut want = vec![
        "release",
        "create",
        tag.as_str(),
        "--verify-tag",
        "--draft",
        "--title",
        tag.as_str(),
        "--notes-file",
    ];
    assert_eq!(created[..want.len()], want[..]);
    let files: Vec<String> = assets.iter().map(|name| format!("{path}/{name}")).collect();
    if version.contains('-') {
        want.push("--prerelease");
    }
    // After the notes' path: the pre-release mark of a version that has one, then the files.
    let rest: Vec<&str> = want[8..]
        .iter()
        .copied()
        .chain(files.iter().map(String::as_str))
        .collect();
    assert_eq!(created[9..], rest[..]);
    assert_eq!(
        std::fs::read_to_string(gh.join("notes")).unwrap().trim(),
        section
    );
    assert_eq!(
        std::fs::read_to_string(gh.join("edit")).unwrap(),
        format!("release\nedit\n{tag}\n--draft=false\n")
    );
    let mut drafted: Vec<String> = std::fs::read_dir(gh.join("draft"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    drafted.sort_unstable();
    assert_eq!(drafted, sorted);
    for dir in [&dir, &bin, &gh] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A signature is checked against the release workflow of this repository on the release's tag, which the script
/// writes from the version; only a dry run checks against the ref it runs on.
#[cfg(unix)]
#[test]
fn a_release_s_identity_is_the_workflow_on_the_version_s_tag() {
    let version = workspace_version();
    let tag = format!("v{version}");
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let repository = manifest["workspace"]["package"]["repository"]
        .as_str()
        .unwrap();
    assert!(
        repository.starts_with("https://github.com/"),
        "{repository}"
    );
    let identity = |env: &[(&str, &str)]| outcome(dist_with(&["identity"], env, ""));
    let on_tag = [
        ("GITHUB_REF_TYPE", "tag"),
        ("GITHUB_REF_NAME", tag.as_str()),
    ];
    let released = format!("{repository}/{WORKFLOW}@refs/tags/{tag}\n");
    assert_eq!(
        identity(&on_tag),
        (Some(0), released.clone(), String::new())
    );
    // The ref of the run is not what names a release.
    let mut elsewhere = on_tag.to_vec();
    elsewhere.push(("GITHUB_REF", "refs/heads/main"));
    assert_eq!(identity(&elsewhere), (Some(0), released, String::new()));
    assert_eq!(
        identity(&[("GITHUB_REF", "refs/pull/183/merge")]),
        (
            Some(0),
            format!("{repository}/{WORKFLOW}@refs/pull/183/merge\n"),
            String::new()
        )
    );
    let (status, stdout, stderr) = identity(&[]);
    assert_eq!((status, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(stderr.contains("no GITHUB_REF"), "{stderr}");

    // The page gives a user that identity and the script's issuer, in the command the script runs.
    let script = read(SCRIPT);
    let issuer = bash_constant(&script, "ISSUER");
    assert_eq!(issuer, "https://token.actions.githubusercontent.com");
    let checklist = read("docs/releasing.md");
    for needle in [
        "cosign verify-blob".to_owned(),
        format!("--certificate-identity {repository}/{WORKFLOW}@refs/tags/vX.Y.Z"),
        format!("--certificate-oidc-issuer {issuer}"),
        "--bundle".to_owned(),
        "sha256sum --check".to_owned(),
        "shasum -a 256 --check".to_owned(),
        "Get-FileHash".to_owned(),
        "`SHA256SUMS`".to_owned(),
        "`<file>.sigstore.json`".to_owned(),
        format!("cosign {}", bash_constant(&script, "COSIGN_VERSION")),
        "ROADMAP 10.5.2".to_owned(),
    ] {
        assert!(
            checklist.contains(&needle),
            "docs/releasing.md: no `{needle}`"
        );
    }
    assert!(
        script.lines().any(|l| code(l).trim()
            == "cosign verify-blob \"$1\" --bundle \"$2\" --certificate-identity \"$3\" --certificate-oidc-issuer \"$ISSUER\""),
        "{SCRIPT}: the command of docs/releasing.md"
    );
    assert!(super::stability::is_version(bash_constant(
        &script,
        "COSIGN_VERSION"
    )));
    let sum = bash_constant(&script, "COSIGN_SHA256");
    assert!(
        sum.len() == 64 && sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{sum}"
    );
    let security = read("SECURITY.md");
    assert!(
        security.contains("docs/releasing.md#verifying-a-download"),
        "SECURITY.md does not link the page's `Verifying a download`"
    );
    assert!(checklist.contains("\n### Verifying a download\n"));
}

/// Which runs sign: a pushed tag, a manual run on a branch, and a pull request of this repository that changes the
/// workflow or the script. Every signature is a permanent public log entry, so nothing else does, and a manual run
/// on a tag fails.
#[cfg(unix)]
#[test]
fn a_run_signs_on_a_tag_a_manual_run_or_a_pull_request_that_changes_the_workflow() {
    let signs = |env: &[(&str, &str)], changed: &str| {
        let (code, stdout, stderr) = outcome(dist_with(&["signing"], env, changed));
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{env:?}");
        match stdout.as_str() {
            "true\n" => true,
            "false\n" => false,
            other => panic!("{env:?}: {other:?}"),
        }
    };
    let own = [
        ("GITHUB_EVENT_NAME", "pull_request"),
        ("GITHUB_REPOSITORY", "owner/persia"),
        ("PR_HEAD_REPOSITORY", "owner/persia"),
    ];
    assert!(signs(&own, ".github/workflows/release.yml\n"));
    assert!(signs(
        &own,
        "Cargo.lock\nscripts/dist.sh\ndocs/releasing.md\n"
    ));
    // A dependency bump, a release pull request, a file that only resembles one of the two.
    for changed in [
        "",
        "Cargo.lock\n",
        "Cargo.toml\nCargo.lock\nCHANGELOG.md\nrust-toolchain.toml\n",
        "scripts/dist.sh.orig\nscripts/dist\nother/scripts/dist.sh\n.github/workflows/release.yml.bak\n",
    ] {
        assert!(!signs(&own, changed), "{changed:?}");
    }
    // A fork's pull request, whatever it changes; and a pull request whose repositories are not known.
    for (base, head) in [
        ("owner/persia", "fork/persia"),
        ("owner/persia", ""),
        ("", ""),
    ] {
        let fork = [
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("GITHUB_REPOSITORY", base),
            ("PR_HEAD_REPOSITORY", head),
        ];
        assert!(!signs(&fork, "scripts/dist.sh\n"), "{base:?} from {head:?}");
    }
    assert!(signs(
        &[("GITHUB_EVENT_NAME", "push"), ("GITHUB_REF_TYPE", "tag")],
        ""
    ));
    assert!(signs(&[("GITHUB_EVENT_NAME", "workflow_dispatch")], ""));
    assert!(signs(
        &[
            ("GITHUB_EVENT_NAME", "workflow_dispatch"),
            ("GITHUB_REF_TYPE", "branch"),
            ("GITHUB_REF_NAME", "main"),
        ],
        ""
    ));
    // A manual run on a tag would be given that tag's identity, for archives that are not its release's: it fails,
    // and nothing after the first job runs.
    let version = workspace_version();
    let (code, stdout, stderr) = outcome(dist_with(
        &["signing"],
        &[
            ("GITHUB_EVENT_NAME", "workflow_dispatch"),
            ("GITHUB_REF_TYPE", "tag"),
            ("GITHUB_REF_NAME", &format!("v{version}")),
        ],
        "",
    ));
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "a manual run on the tag v{version} would sign as that release"
        )),
        "{stderr}"
    );
    // A push of a branch, another event, none.
    assert!(!signs(
        &[("GITHUB_EVENT_NAME", "push"), ("GITHUB_REF_TYPE", "branch")],
        ""
    ));
    assert!(!signs(
        &[("GITHUB_EVENT_NAME", "schedule")],
        "scripts/dist.sh\n"
    ));
    assert!(!signs(&[], "scripts/dist.sh\n"));
}

/// The release notes are the version's section of the changelog; a tag has no other source, and a long section is
/// cut before an entry, and always under what GitHub takes, with a pointer to the rest.
#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)] // one changelog after another, each a few lines
fn the_release_notes_are_the_version_s_section_of_the_changelog() {
    let dir = scratch("notes");
    let file = dir.join("CHANGELOG.md");
    let path = file.to_str().unwrap();
    let version = workspace_version();
    let tag = format!("v{version}");
    let on_tag = [
        ("GITHUB_REF_TYPE", "tag"),
        ("GITHUB_REF_NAME", tag.as_str()),
    ];
    let notes = |env: &[(&str, &str)], text: &str| {
        std::fs::write(&file, text).unwrap();
        outcome(dist_with(&["notes", path], env, ""))
    };
    let section = "\n### Added\n- One thing.\n\n### Fixed\n- [Another] thing: with a colon.\n";
    let closing =
        "\n<!--\nSections per release\n-->\n\n[Unreleased]: https://example.org/compare\n";
    let released = format!(
        "# Changelog\n\n## [Unreleased]\n\n### Added\n- Not released.\n\n## [{version}] - 2026-12-12\n{section}\n\
         ## [{version}-rc.1] - 2026-12-01\n\n### Added\n- Earlier.\n{closing}"
    );
    for env in [&on_tag[..], &[]] {
        assert_eq!(
            notes(env, &released),
            (Some(0), section.to_owned(), String::new())
        );
    }
    // The last section ends at the file's closing comment and link references.
    let last = format!(
        "# Changelog\n\n## [Unreleased]\n\n## [{version}] - 2026-12-12\n{section}{closing}"
    );
    assert_eq!(
        notes(&on_tag, &last),
        (Some(0), section.to_owned(), String::new())
    );

    // No section for the version: a tag fails, a dry run reads `[Unreleased]`.
    let unreleased = format!(
        "# Changelog\n\n## [Unreleased]\n{section}\n## [9.9.9] - 2026-01-01\n\n- Old.\n{closing}"
    );
    let (code, stdout, stderr) = notes(&on_tag, &unreleased);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.contains(&format!("has no section `## [{version}]` with text")),
        "{stderr}"
    );
    assert_eq!(
        notes(&[], &unreleased),
        (Some(0), section.to_owned(), String::new())
    );
    // A heading with nothing under it is not release notes either.
    let empty = format!(
        "# Changelog\n\n## [Unreleased]\n\n## [{version}] - 2026-12-12\n\n## [9.9.9] - 2026-01-01\n\n- Old.\n"
    );
    assert_eq!(notes(&on_tag, &empty).0, Some(1));
    assert_eq!(notes(&[], &empty).0, Some(1));

    // Longer than GitHub takes (125 000 characters): whole entries up to the script's limit, then where the rest is.
    let script = read(SCRIPT);
    let limit: usize = bash_constant(&script, "NOTES_LIMIT").parse().unwrap();
    assert!(limit < 125_000 - 1_000, "{limit}");
    let line = format!("- {}\n", "entry ".repeat(16));
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let repository = manifest["workspace"]["package"]["repository"]
        .as_str()
        .unwrap();
    // A little over the limit, and forty times it: the second is more than a pipe or a reader's buffer holds, so
    // a reader that stopped at the cut would leave the writer with a broken pipe (the workflow's first signing run
    // failed there, on the 200 000 bytes of `[Unreleased]`).
    for lines in [limit / line.len() + 50, 40 * limit / line.len()] {
        let long = format!(
            "## [{version}] - 2026-12-12\n\n### Added\n{}",
            line.repeat(lines)
        );
        let (code, stdout, stderr) = notes(&on_tag, &long);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{lines} lines");
        assert!(
            stdout.len() > limit - line.len() && stdout.len() < 125_000,
            "{}",
            stdout.len()
        );
        let (body, rest) = stdout.trim_end().rsplit_once("\n\n").unwrap();
        assert!(
            body.lines().skip(2).all(|l| format!("{l}\n") == line),
            "a cut line"
        );
        assert!(rest.starts_with("(Cut here: "), "{rest}");
        assert!(
            rest.ends_with(&format!("{repository}/blob/{tag}/CHANGELOG.md)")),
            "{rest}"
        );
    }
    // No entry is cut in two: the cut comes before the first entry that starts past the limit.
    let entry = format!("- {}\n  {}\n", "entry ".repeat(16), "more ".repeat(16));
    let long = format!(
        "## [{version}] - 2026-12-12\n\n### Added\n{}",
        entry.repeat(limit / entry.len() + 50)
    );
    let (code, stdout, stderr) = notes(&on_tag, &long);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let (body, rest) = stdout.trim_end().rsplit_once("\n\n").unwrap();
    assert!(rest.starts_with("(Cut here: "), "{rest}");
    assert!(
        body.ends_with(entry.trim_end_matches('\n')),
        "an entry cut in two"
    );
    assert!(
        body.len() > limit - entry.len() && body.len() <= limit + entry.len(),
        "{}",
        body.len()
    );
    // Whatever the section is made of, the notes stay under what GitHub takes: an entry of tens of thousands of
    // bytes that starts before the limit, entries the cut does not know (`* `), one line longer than everything.
    let max: usize = bash_constant(&script, "NOTES_MAX").parse().unwrap();
    assert!(limit < max && max + 1_000 < 125_000, "{limit} {max}");
    let huge = format!("- first\n{}", "  more of the entry\n".repeat(3_000));
    for (what, text) in [
        (
            "a huge entry",
            format!(
                "{}{huge}{}",
                line.repeat((limit - 5_000) / line.len()),
                line.repeat(100)
            ),
        ),
        ("other bullets", "* entry entry entry\n".repeat(10_000)),
        ("one long line", format!("{}\n", "x".repeat(200_000))),
    ] {
        let long = format!("## [{version}] - 2026-12-12\n\n### Added\n{text}");
        let (code, stdout, stderr) = notes(&on_tag, &long);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{what}");
        assert!(stdout.len() < 125_000, "{what}: {}", stdout.len());
        assert!(
            stdout
                .trim_end()
                .lines()
                .last()
                .unwrap()
                .starts_with("(Cut here: "),
            "{what}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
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
