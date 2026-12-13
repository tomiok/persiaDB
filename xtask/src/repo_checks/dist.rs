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
                &digest[1..]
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

/// Runs `bash scripts/dist.sh <args>` as a dry run, with `input` on its standard input.
#[cfg(unix)]
fn dist_reading(args: &[&str], input: &str) -> std::process::Output {
    use std::io::Write as _;
    let mut bash = std::process::Command::new("bash");
    bash.arg(root().join(SCRIPT)).args(args);
    bash.env_remove("GITHUB_REF_TYPE")
        .env_remove("GITHUB_REF_NAME");
    let mut child = bash
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// The [T] of ROADMAP 10.5.15 without a second build: `package` and `verify` pipe `objdump -T <binary>` to the
/// command this test feeds, so a binary that needs a newer glibc than the floor fails both. The lines are in the
/// form objdump prints for an undefined dynamic symbol.
#[cfg(unix)]
#[test]
fn a_binary_that_needs_a_newer_glibc_than_the_floor_fails() {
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
            text.push_str(&format!(
                "0000000000000000  {weak}   DF *UND*\t0000000000000000 ({version}) symbol_{i}\n"
            ));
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
const WINDOWS_DLLS: [&str; 4] = [
    "kernel32.dll",
    "ntdll.dll",
    "bcryptprimitives.dll",
    "api-ms-win-core-synch-l1-2-0.dll",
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
    let mut text = String::from(
        "\npersia.exe:     file format pei-x86-64\n\nThe Data Directory\n\
         Entry 1 00000000006ad2e4 00000104 Import Directory [parts of .idata]\n\
         Entry c 0000000000567000 00000480 Import Address Table Directory\n",
    );
    if let Some((address, size)) = delay {
        text.push_str(&format!(
            "Entry d {address} {size} Delay Import Directory\n"
        ));
    }
    text.push_str("Entry e 0000000000000000 00000000 CLR Runtime Header\n\nThe Import Tables\n");
    for dll in dlls {
        text.push_str(&format!(
            " lookup 006ad4e8 time 00000000 fwd 00000000 name 006ad9d6 addr 00567000\n\n\
             {indent}DLL Name: {dll}\n{indent}vma:  Hint/Ord Member-Name Bound-To\n{indent}6ad9e4\t    0  WaitOnAddress\n\n"
        ));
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
    // One DLL outside the list is enough, a part of Windows or not.
    for other in [
        "ws2_32.dll",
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
