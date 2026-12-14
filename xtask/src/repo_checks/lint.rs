//! The lint of the shell scripts and the workflows (ROADMAP 10.5.24): `scripts/lint.sh`, which runs shellcheck on
//! `scripts/*.sh` and actionlint on `.github/workflows/`.
//!
//! - **Where it runs.** CI's lint job and the justfile's `lint` recipe, which `just check` runs, each call the script
//!   with no argument.
//! - **The tools.** shellcheck and actionlint are downloads the script pins: one version each, and for each of four
//!   machines (Linux and macOS, `x86_64` and 64-bit Arm) an archive and its SHA-256. A download that is not the
//!   pinned archive is refused and leaves nothing behind, and a kept archive that no longer matches is fetched again.
//! - **What fails.** The tests run the script in a tree of its own with stand-ins for `curl`, shellcheck and
//!   actionlint, which shows what the script does with their answers: a finding in a script or in a workflow fails,
//!   and so does a tool that passes a script or a workflow with a finding added, or an actionlint whose shellcheck
//!   rule is off. What the real tools report is the lint's own run to show, in CI and in `just check`.

use super::dist::{bash_array, code, jobs};
use super::guides::read;

const SCRIPT: &str = "scripts/lint.sh";

/// The machines the tools are pinned for, as `uname -sm` prints them.
pub(super) const MACHINES: [&str; 4] = [
    "Linux x86_64",
    "Linux aarch64",
    "Darwin arm64",
    "Darwin x86_64",
];

/// The two tools: the name, the script's version constant and its array of archives.
const TOOLS: [(&str, &str, &str); 2] = [
    ("shellcheck", "SHELLCHECK_VERSION", "SHELLCHECK_ARCHIVES"),
    ("actionlint", "ACTIONLINT_VERSION", "ACTIONLINT_ARCHIVES"),
];

/// The value of the script's constant `name=<value>`, written once at the start of a line.
fn constant<'a>(script: &'a str, name: &str) -> &'a str {
    let prefix = format!("{name}=");
    let values: Vec<&str> = script
        .lines()
        .filter_map(|l| l.strip_prefix(&prefix))
        .collect();
    assert_eq!(values.len(), 1, "{SCRIPT}: one `{name}=` line");
    code(values[0]).trim()
}

/// The entries of the script's array `name`: `(machine, part of the archive's name, sha256)`.
fn archives<'a>(script: &'a str, name: &str) -> Vec<(&'a str, &'a str, &'a str)> {
    bash_array(script, name)
        .into_iter()
        .map(|entry| {
            let fields: Vec<&str> = entry
                .strip_prefix('\'')
                .and_then(|e| e.strip_suffix('\''))
                .unwrap_or_else(|| panic!("{SCRIPT}: `{entry}` of {name} is not in single quotes"))
                .split('|')
                .collect();
            assert_eq!(fields.len(), 3, "{SCRIPT}: `{entry}` of {name}");
            (fields[0], fields[1], fields[2])
        })
        .collect()
}

#[test]
fn the_two_tools_are_pinned_by_version_and_sha256_for_four_machines() {
    let script = read(SCRIPT);
    let mut sums = std::collections::BTreeSet::new();
    for (tool, version, array) in TOOLS {
        let version = constant(&script, version);
        assert!(
            super::stability::is_version(version),
            "{SCRIPT}: {tool} {version}"
        );
        let entries = archives(&script, array);
        assert_eq!(
            entries.iter().map(|e| e.0).collect::<Vec<_>>(),
            MACHINES,
            "{SCRIPT}: the machines of {array}"
        );
        for (machine, part, sum) in entries {
            assert!(
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_'),
                "{SCRIPT}: {array}, {machine}: `{part}`"
            );
            assert!(
                sum.len() == 64 && sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "{SCRIPT}: {array}, {machine}: `{sum}` is not a SHA-256"
            );
            assert!(sums.insert(sum), "{SCRIPT}: the SHA-256 {sum} twice");
        }
    }
    // The downloads are the tools' own releases, over HTTPS and nothing else, and each is checked before it is kept.
    for needle in [
        "https://github.com/koalaman/shellcheck/releases/download/v$SHELLCHECK_VERSION/shellcheck-v$SHELLCHECK_VERSION.$part.tar.gz",
        "https://github.com/rhysd/actionlint/releases/download/v$ACTIONLINT_VERSION/actionlint_${ACTIONLINT_VERSION}_$part.tar.gz",
        "if ! curl --proto '=https' --tlsv1.2 -fsSL -o \"$part\" \"$url\"; then",
        "if ! matches \"$part\" \"$sum\"; then",
        "mv -f \"$part\" \"$TOOLS/$archive\"",
    ] {
        assert!(script.contains(needle), "{SCRIPT}: no `{needle}`");
    }
}

/// What the script gives each tool: every severity of shellcheck fails, a caller's options and configuration do not
/// reach it, and actionlint runs the pinned shellcheck and no pyflakes.
#[test]
fn the_script_runs_the_tools_without_the_caller_s_options() {
    let script = read(SCRIPT);
    let lines: Vec<&str> = script.lines().map(|l| code(l).trim()).collect();
    for line in [
        "unset SHELLCHECK_OPTS",
        "\"$SHELLCHECK\" --norc --severity=style \"$@\"",
        "\"$ACTIONLINT\" -no-color -shellcheck \"$SHELLCHECK\" -pyflakes \"\" \"$@\"",
        "shellcheck scripts/*.sh || die \"shellcheck has findings in scripts/*.sh (above)\"",
        "actionlint || die \"actionlint has findings in .github/workflows/ (above)\"",
    ] {
        assert!(lines.contains(&line), "{SCRIPT}: no line `{line}`");
    }
}

#[test]
fn ci_s_lint_job_and_just_check_run_the_script() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    let (_, lint) = all
        .iter()
        .find(|(name, _)| *name == "lint")
        .expect("ci.yml: the job `lint`");
    assert!(
        lint.iter()
            .any(|l| l.trim() == "- run: bash scripts/lint.sh"),
        "ci.yml: the lint job does not run `bash scripts/lint.sh`"
    );
    let justfile = read("justfile");
    let recipe: Vec<&str> = justfile
        .lines()
        .skip_while(|l| *l != "lint:")
        .skip(1)
        .take_while(|l| l.starts_with("    "))
        .map(str::trim)
        .collect();
    assert!(
        recipe.contains(&"bash scripts/lint.sh"),
        "justfile: the recipe `lint` does not run `bash scripts/lint.sh`: {recipe:?}"
    );
    let check = justfile
        .lines()
        .find_map(|l| l.strip_prefix("check:"))
        .expect("justfile: the recipe `check`");
    assert!(
        check.split_whitespace().any(|recipe| recipe == "lint"),
        "justfile: `check` does not run `lint`"
    );
    assert!(
        read("CONTRIBUTING.md").contains("bash scripts/lint.sh"),
        "CONTRIBUTING.md does not name `bash scripts/lint.sh`"
    );
}

/// A `curl` for the tests, which download nothing: it takes the one call of the script and no other arguments,
/// writes the address to `$FAKE_SERVED/log`, and answers with the file of that name in `$FAKE_SERVED`.
#[cfg(unix)]
const FAKE_CURL: &str = r#"#!/bin/sh
[ "$#" = 7 ] && [ "$1" = --proto ] && [ "$2" = =https ] && [ "$3" = --tlsv1.2 ] && [ "$4" = -fsSL ] \
    && [ "$5" = -o ] || exit 64
echo "$7" >> "$FAKE_SERVED/log"
cp "$FAKE_SERVED/${7##*/}" "$6"
"#;

/// A shellcheck for the tests: it finds the line `echo $1` and nothing else, and none with `FAKE_BLIND_SHELLCHECK`
/// set. It refuses any call but the script's, and a `SHELLCHECK_OPTS` the script should have removed. With
/// `FAKE_VERSION` set it says it is that version.
#[cfg(unix)]
const FAKE_SHELLCHECK: &str = r#"#!/bin/sh
if [ "$#" = 1 ] && [ "$1" = --version ]; then echo "version: ${FAKE_VERSION:-@VERSION@}"; exit 0; fi
[ "$1" = --norc ] && [ "$2" = --severity=style ] && [ "$#" -gt 2 ] && [ -z "${SHELLCHECK_OPTS:-}" ] || exit 64
shift 2
status=0
for file in "$@"; do
    if [ -z "${FAKE_BLIND_SHELLCHECK:-}" ] && grep -q -x 'echo \$1' "$file"; then
        echo "In $file: SC2086 (info): Double quote to prevent globbing and word splitting."
        status=1
    fi
done
exit "$status"
"#;

/// An actionlint for the tests: in the files it is given, or in the tree's workflows without any, it finds the
/// expression `github.no_such_property` (not with `FAKE_NO_EXPRESSIONS` set) and a `run:` line `echo $HOME` (not
/// with `FAKE_NO_SHELLCHECK` set, as the real one stays silent without a shellcheck it can run). It refuses any
/// call but the script's.
#[cfg(unix)]
const FAKE_ACTIONLINT: &str = r#"#!/bin/sh
if [ "$#" = 1 ] && [ "$1" = -version ]; then echo "@VERSION@"; exit 0; fi
[ "$1" = -no-color ] && [ "$2" = -shellcheck ] && [ -x "$3" ] && [ "$4" = -pyflakes ] && [ -z "$5" ] || exit 64
shift 5
if [ "$#" = 0 ]; then set -- .github/workflows/*.yml; fi
status=0
for file in "$@"; do
    if [ -z "${FAKE_NO_EXPRESSIONS:-}" ] && grep -q 'github\.no_such_property' "$file"; then
        echo "$file:7:21: property \"no_such_property\" is not defined in object type {} [expression]"
        status=1
    fi
    if [ -z "${FAKE_NO_SHELLCHECK:-}" ] && grep -q 'run: echo \$HOME$' "$file"; then
        echo "$file:8:9: shellcheck reported issue in this script: SC2086:info:1:6: Double quote [shellcheck]"
        status=1
    fi
done
exit "$status"
"#;

#[cfg(unix)]
pub(super) fn executable(file: &std::path::Path, text: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The SHA-256 of a file, by the tool the script itself uses on this machine.
#[cfg(unix)]
pub(super) fn sha256(file: &std::path::Path) -> String {
    let out = std::process::Command::new("sha256sum")
        .arg(file)
        .output()
        .or_else(|_| {
            std::process::Command::new("shasum")
                .args(["-a", "256"])
                .arg(file)
                .output()
        })
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

/// A tree of its own for a copy of the script, with stand-ins for everything it reaches outside: `scripts/lint.sh`
/// pinned to archives made here, which hold the stand-in tools and which the stand-in `curl` of `bin/` serves from
/// `served/`; a second script and a workflow, both without a finding. `None` on a machine the script has no pins
/// for.
#[cfg(unix)]
struct Tree {
    root: std::path::PathBuf,
    /// The addresses the script asks `curl` for, shellcheck's first.
    urls: [String; 2],
}

#[cfg(unix)]
impl Tree {
    fn new(test: &str) -> Option<Self> {
        let uname = std::process::Command::new("uname")
            .arg("-sm")
            .output()
            .unwrap();
        let machine = String::from_utf8(uname.stdout).unwrap().trim().to_owned();
        let at = MACHINES.iter().position(|m| *m == machine)?;
        let root =
            std::env::temp_dir().join(format!("persia-xtask-lint-{test}-{}", std::process::id()));
        if root.exists() {
            std::fs::remove_dir_all(&root).unwrap();
        }
        let served = root.join("served");
        std::fs::create_dir_all(&served).unwrap();
        std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
        std::fs::write(
            root.join(".github/workflows/ci.yml"),
            "name: ci\non: push\njobs:\n  test:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: echo ok\n",
        )
        .unwrap();
        executable(
            &root.join("scripts/other.sh"),
            "#!/usr/bin/env bash\necho ok\n",
        );
        executable(&root.join("bin/curl"), FAKE_CURL);

        let script = read(SCRIPT);
        let mut copy = script.clone();
        let mut urls = Vec::new();
        for ((tool, version, array), stand_in) in
            TOOLS.into_iter().zip([FAKE_SHELLCHECK, FAKE_ACTIONLINT])
        {
            let version = constant(&script, version);
            let (_, part, pinned) = archives(&script, array)[at];
            // The archive's name and the path of the binary inside it, as each tool's releases have them.
            let (archive, member, address) = if tool == "shellcheck" {
                (
                    format!("shellcheck-v{version}.{part}.tar.gz"),
                    format!("shellcheck-v{version}/shellcheck"),
                    format!("https://github.com/koalaman/shellcheck/releases/download/v{version}"),
                )
            } else {
                (
                    format!("actionlint_{version}_{part}.tar.gz"),
                    "actionlint".to_owned(),
                    format!("https://github.com/rhysd/actionlint/releases/download/v{version}"),
                )
            };
            let staging = root.join("staging").join(tool);
            executable(
                &staging.join(&member),
                &stand_in.replace("@VERSION@", version),
            );
            let top = member.split('/').next().unwrap();
            let tar = std::process::Command::new("tar")
                .arg("-czf")
                .arg(served.join(&archive))
                .arg("-C")
                .arg(&staging)
                .arg(top)
                .status()
                .unwrap();
            assert!(tar.success());
            copy = copy.replace(pinned, &sha256(&served.join(&archive)));
            urls.push(format!("{address}/{archive}"));
        }
        assert_ne!(copy, script);
        executable(&root.join(SCRIPT), &copy);
        Some(Self {
            root,
            urls: [urls[0].clone(), urls[1].clone()],
        })
    }

    /// Runs the copy of the script with `args` and the variables `env`: its exit code, standard output and
    /// standard error. A caller's `SHELLCHECK_OPTS` is set, which the stand-in shellcheck refuses to see.
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> (Option<i32>, String, String) {
        let path = std::env::var("PATH").unwrap();
        let out = std::process::Command::new("bash")
            .arg(self.root.join(SCRIPT))
            .args(args)
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            .env("FAKE_SERVED", self.root.join("served"))
            .env("SHELLCHECK_OPTS", "--exclude=SC2086")
            .env_remove("LINT_TOOLS")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    /// The addresses `curl` was asked for so far.
    fn asked(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("served/log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(unix)]
impl Drop for Tree {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            std::fs::remove_dir_all(&self.root).unwrap();
        }
    }
}

/// The script runs where its interpreter is: CI's Linux and macOS test jobs (bash 3.2 there). The tests that run it
/// are `cfg(unix)`, as those of `scripts/dist.sh` are.
#[cfg(unix)]
#[test]
fn the_lint_passes_a_clean_tree_and_downloads_each_tool_once() {
    let Some(tree) = Tree::new("clean") else {
        return;
    };
    let (code, stdout, stderr) = tree.run(&[], &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    let said: Vec<&str> = stdout.lines().collect();
    assert_eq!(said.len(), 3, "{stdout}");
    assert!(
        said[0].starts_with("lint: shellcheck ")
            && said[0].ends_with("scripts/lint.sh scripts/other.sh")
    );
    assert!(
        said[1].starts_with("lint: actionlint ") && said[1].ends_with(".github/workflows/ci.yml")
    );
    assert_eq!(
        said[2],
        "lint: a script and a workflow with a finding added each fail"
    );
    assert_eq!(tree.asked(), tree.urls);
    // A second run finds both archives, checks them and downloads nothing.
    let (code, _, stderr) = tree.run(&[], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(tree.asked(), tree.urls);
    // `tools` prints the two binaries, each unpacked from its archive under the tools directory.
    let (code, stdout, stderr) = tree.run(&["tools"], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    let paths: Vec<&str> = stdout.lines().collect();
    assert_eq!(paths.len(), 2, "{stdout}");
    for (path, tool) in paths.iter().zip(["shellcheck", "actionlint"]) {
        assert!(
            path.starts_with(&format!("target/tools/{tool}-"))
                && path.ends_with(&format!("/{tool}")),
            "{path}"
        );
        assert!(tree.root.join(path).is_file(), "{path}");
    }
    // The tools directory holds the two archives and the two tools, and nothing a run unpacked on the way.
    let held = || {
        std::fs::read_dir(tree.root.join("target/tools"))
            .unwrap()
            .count()
    };
    assert_eq!(held(), 4);
    // A kept archive that is no longer the pinned one is downloaded again, and the run passes on the new copy.
    let kept = tree.urls[0].rsplit('/').next().unwrap();
    std::fs::write(tree.root.join("target/tools").join(kept), "damaged").unwrap();
    let (code, _, stderr) = tree.run(&[], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(tree.asked(), [&tree.urls[..], &tree.urls[..1]].concat());
    // Another tools directory, and an argument that is no command.
    let (code, stdout, stderr) = tree.run(&["tools"], &[("LINT_TOOLS", "elsewhere")]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.starts_with("elsewhere/shellcheck-"), "{stdout}");
    // A binary that does not say it is the pinned version is not run on anything.
    let (code, stdout, stderr) = tree.run(&[], &[("FAKE_VERSION", "0.0.1")]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with("lint: shellcheck-v")
            && stderr.contains("/shellcheck of target/tools/shellcheck-v")
            && stderr.contains(".tar.gz is not shellcheck "),
        "{stderr}"
    );
    assert_eq!(held(), 4, "the refused binary was left under target/tools");
    let (code, stdout, stderr) = tree.run(&["all"], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with("lint: usage: scripts/lint.sh "),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn a_download_that_is_not_the_pinned_archive_is_refused_and_nothing_is_kept() {
    let Some(tree) = Tree::new("download") else {
        return;
    };
    let archive = tree.urls[1].rsplit('/').next().unwrap();
    // actionlint's archive with one more byte: not the pinned bytes.
    let served = tree.root.join("served").join(archive);
    let mut bytes = std::fs::read(&served).unwrap();
    bytes.push(0);
    std::fs::write(&served, bytes).unwrap();
    for command in [
        &[][..],
        &["tools"],
        &["scripts"],
        &["workflows"],
        &["seeded"],
    ] {
        let (code, stdout, stderr) = tree.run(command, &[]);
        assert_eq!(
            (code, stdout.as_str()),
            (Some(1), ""),
            "{command:?}: {stderr}"
        );
        assert!(
            stderr.starts_with(&format!(
                "lint: {} is not the actionlint with SHA-256 ",
                tree.urls[1]
            )),
            "{command:?}: {stderr}"
        );
        let tools = tree.root.join("target/tools");
        let mut kept: Vec<String> = std::fs::read_dir(&tools)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("actionlint"))
            .collect();
        kept.sort();
        assert!(kept.is_empty(), "{command:?}: {kept:?}");
    }
    // Nothing to download from: the failure names the address.
    std::fs::remove_file(&served).unwrap();
    let (code, stdout, stderr) = tree.run(&[], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.ends_with(&format!("lint: could not download {}\n", tree.urls[1])),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn a_finding_in_a_script_or_in_a_workflow_fails_the_lint() {
    let Some(tree) = Tree::new("finding") else {
        return;
    };
    let other = tree.root.join("scripts/other.sh");
    let clean = std::fs::read_to_string(&other).unwrap();
    std::fs::write(&other, format!("{clean}echo $1\n")).unwrap();
    for command in [&[][..], &["scripts"]] {
        let (code, stdout, stderr) = tree.run(command, &[]);
        assert_eq!(code, Some(1), "{command:?}: {stdout}{stderr}");
        assert!(stdout.contains("scripts/other.sh: SC2086"), "{stdout}");
        assert!(
            stderr.ends_with("lint: shellcheck has findings in scripts/*.sh (above)\n"),
            "{stderr}"
        );
    }
    std::fs::write(&other, clean).unwrap();
    let workflow = tree.root.join(".github/workflows/ci.yml");
    let clean = std::fs::read_to_string(&workflow).unwrap();
    for finding in [
        "      - run: echo \"${{ github.no_such_property }}\"\n",
        "      - run: echo $HOME\n",
    ] {
        std::fs::write(&workflow, format!("{clean}{finding}")).unwrap();
        for command in [&[][..], &["workflows"]] {
            let (code, stdout, stderr) = tree.run(command, &[]);
            assert_eq!(code, Some(1), "{command:?}: {stdout}{stderr}");
            assert!(stdout.contains(".github/workflows/ci.yml:"), "{stdout}");
            assert!(
                stderr.ends_with("lint: actionlint has findings in .github/workflows/ (above)\n"),
                "{stderr}"
            );
        }
    }
    std::fs::write(&workflow, clean).unwrap();
    let (code, _, stderr) = tree.run(&[], &[]);
    assert_eq!(code, Some(0), "{stderr}");
}

/// A lint that finds nothing shows nothing unless its tools find what is there: each of these tools passes the
/// tree's files, and fails the run in `seeded`.
#[cfg(unix)]
#[test]
fn a_tool_that_misses_an_added_finding_fails_the_lint() {
    let Some(tree) = Tree::new("seeded") else {
        return;
    };
    for (env, message) in [
        (
            &[("FAKE_BLIND_SHELLCHECK", "1")][..],
            "lint: a copy of scripts/lint.sh with an unquoted $1 added passes shellcheck\n",
        ),
        (
            &[("FAKE_NO_EXPRESSIONS", "1"), ("FAKE_NO_SHELLCHECK", "1")],
            "lint: a workflow with a wrong expression and an unquoted $HOME passes actionlint\n",
        ),
    ] {
        for command in [&[][..], &["seeded"]] {
            let (code, _, stderr) = tree.run(command, env);
            assert_eq!((code, stderr.as_str()), (Some(1), message), "{command:?}");
        }
    }
    // An actionlint that fails the workflow on one of the two findings only: the other rule is off.
    for (env, message) in [
        (
            ("FAKE_NO_EXPRESSIONS", "1"),
            "lint: actionlint does not report the wrong expression of the seeded workflow: ",
        ),
        (
            ("FAKE_NO_SHELLCHECK", "1"),
            "lint: actionlint does not report shellcheck's finding in the seeded workflow's `run:` line: ",
        ),
    ] {
        let (code, _, stderr) = tree.run(&["seeded"], &[env]);
        assert_eq!(code, Some(1), "{stderr}");
        assert!(stderr.starts_with(message), "{stderr}");
    }
    // The checks before `seeded` pass with such tools: only `seeded` shows them.
    for command in ["scripts", "workflows"] {
        let env = [
            ("FAKE_BLIND_SHELLCHECK", "1"),
            ("FAKE_NO_EXPRESSIONS", "1"),
            ("FAKE_NO_SHELLCHECK", "1"),
        ];
        let (code, _, stderr) = tree.run(&[command], &env);
        assert_eq!(code, Some(0), "{command}: {stderr}");
    }
}
