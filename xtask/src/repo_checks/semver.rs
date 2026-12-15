//! The semver check of `persia`'s public API (ROADMAP 10.5.12): `scripts/semver.sh`, which runs cargo-semver-checks
//! on `persia` against its newest release on crates.io.
//!
//! - **Where it runs.** CI's `semver` job and the justfile's `semver` recipe, which `just check` runs, each call the
//!   script with no argument.
//! - **The tool.** cargo-semver-checks is a download the script pins, one version and for each of four machines an
//!   archive and its SHA-256, and a dependency of no crate. A download that is not the pinned archive is refused and
//!   leaves nothing behind.
//! - **What is checked.** The surface `docs/stability.md` covers: `persia` with its default features and `async`. A
//!   workspace version that is released (on crates.io, not yanked) is checked as a minor release of itself, or as a
//!   major one when the section `[Unreleased]` of `CHANGELOG.md` declares a break of `persia`, so a break fails until
//!   its pull request declares it. Another version (the release PR's) is left to the tool, which reads the bump from
//!   it, unless `[Unreleased]` declares a break of the release after it.
//! - **What fails.** The tests run the script in a tree of its own with stand-ins for `curl` and for the tool, which
//!   shows what it asks the tool for and what it does with the answer. What the real tool reports on `persia` is the
//!   job's own run to show, in CI and in `just check`.

use super::dist::{bash_array, code, jobs};
use super::guides::read;
#[cfg(unix)]
use super::lint::{executable, sha256};

const SCRIPT: &str = "scripts/semver.sh";
/// The list of accepted snapshot changes the script reads (ROADMAP 10.5.32).
const ACCEPTED: &str = "scripts/semver-accepted.txt";

/// The machines the tool is pinned for, as `uname -sm` prints them, with the target of the archive each gets.
const MACHINES: [(&str, &str); 4] = [
    ("Linux x86_64", "x86_64-unknown-linux-gnu"),
    ("Linux aarch64", "aarch64-unknown-linux-gnu"),
    ("Darwin arm64", "aarch64-apple-darwin"),
    ("Darwin x86_64", "x86_64-apple-darwin"),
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

/// The script's pins: `(machine, target, sha256)` for each entry of `SEMVER_CHECKS_ARCHIVES`.
fn archives(script: &str) -> Vec<(&str, &str, &str)> {
    bash_array(script, "SEMVER_CHECKS_ARCHIVES")
        .into_iter()
        .map(|entry| {
            let fields: Vec<&str> = entry
                .strip_prefix('\'')
                .and_then(|e| e.strip_suffix('\''))
                .unwrap_or_else(|| panic!("{SCRIPT}: `{entry}` is not in single quotes"))
                .split('|')
                .collect();
            assert_eq!(fields.len(), 3, "{SCRIPT}: `{entry}`");
            (fields[0], fields[1], fields[2])
        })
        .collect()
}

#[test]
fn the_tool_is_pinned_by_version_and_sha256_for_four_machines() {
    let script = read(SCRIPT);
    let version = constant(&script, "SEMVER_CHECKS_VERSION");
    assert!(
        super::stability::is_version(version),
        "{SCRIPT}: cargo-semver-checks {version}"
    );
    let entries = archives(&script);
    assert_eq!(
        entries.iter().map(|e| (e.0, e.1)).collect::<Vec<_>>(),
        MACHINES,
        "{SCRIPT}: the machines of SEMVER_CHECKS_ARCHIVES and the target of each"
    );
    let mut sums = std::collections::BTreeSet::new();
    for (machine, _, sum) in entries {
        assert!(
            sum.len() == 64 && sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{SCRIPT}: {machine}: `{sum}` is not a SHA-256"
        );
        assert!(sums.insert(sum), "{SCRIPT}: the SHA-256 {sum} twice");
    }
    // The download is the tool's own release, over HTTPS and nothing else, and it is checked before it is kept.
    for needle in [
        "url=\"https://github.com/obi1kenobi/cargo-semver-checks/releases/download/v$SEMVER_CHECKS_VERSION/$archive\"",
        "archive=\"cargo-semver-checks-$target.tar.gz\"",
        "if ! curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o \"$part\" \"$url\"; then",
        "if ! matches \"$part\" \"$sum\"; then",
        "mv -f \"$part\" \"$tools/$archive\"",
    ] {
        assert!(script.contains(needle), "{SCRIPT}: no `{needle}`");
    }
}

/// The surface the script checks is the one `docs/stability.md` covers: the default features and `async`, never the
/// heuristic of the tool, which would turn on `internal` and `test-hooks` as well.
#[test]
fn the_script_checks_the_surface_the_stability_page_covers() {
    let script = read(SCRIPT);
    assert_eq!(constant(&script, "PACKAGE"), "persia");
    assert_eq!(constant(&script, "FEATURES"), "async");
    assert_eq!(
        constant(&script, "INDEX"),
        "https://index.crates.io/pe/rs/persia"
    );
    let lines: Vec<&str> = script.lines().map(|l| code(l).trim()).collect();
    for line in [
        "set -- semver-checks -p \"$PACKAGE\" --default-features --features \"$FEATURES\"",
        "set -- \"$@\" --baseline-version \"$version\" --release-type major",
        "set -- \"$@\" --baseline-version \"$version\" --release-type minor",
    ] {
        assert!(lines.contains(&line), "{SCRIPT}: no line `{line}`");
    }
    let stability = read("docs/stability.md");
    let words: Vec<&str> = stability.split_whitespace().collect();
    assert!(
        words.join(" ").contains(
            "as `crates/persia/public-api.txt` records it with the default features and `async`"
        ),
        "docs/stability.md no longer says the surface is the default features and `async`: {SCRIPT} checks that one"
    );
}

#[test]
fn ci_s_semver_job_and_just_check_run_the_script() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    let (_, semver) = all
        .iter()
        .find(|(name, _)| *name == "semver")
        .expect("ci.yml: the job `semver`");
    assert!(
        semver
            .iter()
            .any(|l| l.trim() == "- run: bash scripts/semver.sh"),
        "ci.yml: the semver job does not run `bash scripts/semver.sh`"
    );
    let justfile = read("justfile");
    let recipe: Vec<&str> = justfile
        .lines()
        .skip_while(|l| *l != "semver:")
        .skip(1)
        .take_while(|l| l.starts_with("    "))
        .map(str::trim)
        .collect();
    assert_eq!(
        recipe,
        ["bash scripts/semver.sh"],
        "justfile: the recipe `semver`"
    );
    let check = justfile
        .lines()
        .find_map(|l| l.strip_prefix("check:"))
        .expect("justfile: the recipe `check`");
    assert!(
        check.split_whitespace().any(|recipe| recipe == "semver"),
        "justfile: `check` does not run `semver`"
    );
    for page in ["CONTRIBUTING.md", "CLAUDE.md"] {
        assert!(
            read(page).contains("bash scripts/semver.sh"),
            "{page} does not name `bash scripts/semver.sh`"
        );
    }
}

/// A `curl` for the tests, which downloads nothing: it takes the script's two calls (with three tries each), a
/// download into a file (`-o`) and a read to standard output, writes the address to `$FAKE_SERVED/log`, and
/// answers with the file of the address's last name in `$FAKE_SERVED`, or fails as a 404 makes `curl -f` fail when there is none.
#[cfg(unix)]
const FAKE_CURL: &str = r#"#!/bin/sh
[ "$1" = --proto ] && [ "$2" = =https ] && [ "$3" = --tlsv1.2 ] && [ "$4" = -fsSL ] \
    && [ "$5" = --retry ] && [ "$6" = 3 ] || exit 64
shift 6
if [ "$#" = 3 ] && [ "$1" = -o ]; then
    echo "$3" >> "$FAKE_SERVED/log"
    [ -f "$FAKE_SERVED/${3##*/}" ] || exit 22
    cp "$FAKE_SERVED/${3##*/}" "$2"
elif [ "$#" = 1 ]; then
    echo "$1" >> "$FAKE_SERVED/log"
    [ -f "$FAKE_SERVED/${1##*/}" ] || exit 22
    cat "$FAKE_SERVED/${1##*/}"
else
    exit 64
fi
"#;

/// A cargo-semver-checks for the tests: it says it is `@VERSION@` (or `FAKE_VERSION`), writes the arguments of any
/// other call to `$FAKE_SERVED/ran`, one call a line, and exits with `FAKE_STATUS` (0 by default).
#[cfg(unix)]
const FAKE_TOOL: &str = r#"#!/bin/sh
if [ "$#" = 2 ] && [ "$1" = semver-checks ] && [ "$2" = --version ]; then
    echo "cargo-semver-checks ${FAKE_VERSION:-@VERSION@}"
    exit 0
fi
echo "$*" >> "$FAKE_SERVED/ran"
exit "${FAKE_STATUS:-0}"
"#;

/// A line of crates.io's sparse index for `persia` at `version`, whose package has the SHA-256 `cksum`.
#[cfg(unix)]
fn index_line(version: &str, yanked: bool, cksum: &str) -> String {
    format!(
        "{{\"name\":\"persia\",\"vers\":\"{version}\",\"deps\":[{{\"name\":\"persia-engine\",\"req\":\"={version}\"}}],\
         \"cksum\":\"{cksum}\",\"features\":{{}},\"yanked\":{yanked},\"v\":2}}"
    )
}

/// The public-API snapshot of the release `0.3.0` of the tests' trees: header lines, exhaustive and `#[non_exhaustive]`
/// enums (one generic), unit, tuple and struct variants (one `#[non_exhaustive]`), variant fields, methods, and structs
/// (ROADMAP 10.5.33): with private fields, buildable (one generic), `#[non_exhaustive]` with and without private
/// fields, a unit struct, a tuple struct, and one rendered before the private-fields marker existed (`Legacy`).
/// Unsorted, as a snapshot need not be for the check.
#[cfg(unix)]
const RELEASED: &str = "\
# The public API of `persia` with the feature `async` (ROADMAP 10.1.12): generated by `cargo xtask public-api`
# (`just public-api`) from rustdoc's JSON, on Linux. Do not edit; regenerate it with the change that moves the surface.
#[non_exhaustive] pub enum persia::Fallback
#[non_exhaustive] pub enum persia::Filter
#[non_exhaustive] pub variant persia::Filter::Range { .. }
pub enum persia::Blob<'r>
pub enum persia::Order
pub enum persia::SortKey
pub fn persia::Document::insert_extra(&mut self, name: &str, value: persia::Value)
pub fn persia::Document::new() -> persia::Document
#[non_exhaustive] pub struct persia::Hit
#[non_exhaustive] pub struct persia::Stats { /* private fields */ }
pub field persia::Correction::original: alloc::string::String
pub field persia::Hit::score: f64
pub field persia::Pair::left: T
pub field persia::Stats::hits: u64
pub struct persia::BlobId(_)
pub struct persia::Correction
pub struct persia::Document { /* private fields */ }
pub struct persia::Legacy
pub struct persia::Pair<T>
pub struct persia::Unit
pub variant field persia::Filter::Range::field: persia::FieldId
pub variant field persia::SortKey::Field::order: persia::Order
pub variant persia::Blob::Path(std::path::PathBuf)
pub variant persia::Fallback::Off
pub variant persia::Order::Asc
pub variant persia::SortKey::Field { .. }
";

/// Packs `name` of the directory `dir` into the gzipped tar file `file`.
#[cfg(unix)]
fn tar(file: &std::path::Path, dir: &std::path::Path, name: &str) {
    let status = std::process::Command::new("tar")
        .arg("-czf")
        .arg(file)
        .arg("-C")
        .arg(dir)
        .arg(name)
        .status()
        .unwrap();
    assert!(status.success(), "tar {}", file.display());
}

/// A tree of its own for a copy of the script, with stand-ins for everything it reaches outside: `scripts/semver.sh`
/// pinned to an archive made here, which holds the stand-in tool and which the stand-in `curl` of `bin/` serves from
/// `served/` with the index file `persia` and the package of `persia` 0.3.0 (its snapshot [`RELEASED`]); a
/// `Cargo.toml` with the version `0.3.0`, the snapshot [`RELEASED`] in `crates/persia/public-api.txt`, and `tmp/` for
/// the script's scratch directory. `None` on a machine the script has no pin for.
#[cfg(unix)]
struct Tree {
    root: std::path::PathBuf,
    /// The address of the archive.
    url: String,
    /// The SHA-256 of the package of `persia` 0.3.0.
    package: String,
}

#[cfg(unix)]
impl Tree {
    fn new(test: &str) -> Option<Self> {
        let uname = std::process::Command::new("uname")
            .arg("-sm")
            .output()
            .unwrap();
        let machine = String::from_utf8(uname.stdout).unwrap().trim().to_owned();
        let script = read(SCRIPT);
        let (_, target, pinned) = archives(&script)
            .into_iter()
            .find(|(m, _, _)| *m == machine)?;
        let version = constant(&script, "SEMVER_CHECKS_VERSION");
        let root =
            std::env::temp_dir().join(format!("persia-xtask-semver-{test}-{}", std::process::id()));
        if root.exists() {
            std::fs::remove_dir_all(&root).unwrap();
        }
        let served = root.join("served");
        std::fs::create_dir_all(&served).unwrap();
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace.package]\nversion = \"0.3.0\"\n",
        )
        .unwrap();
        executable(&root.join("bin/curl"), FAKE_CURL);
        let staging = root.join("staging");
        executable(
            &staging.join("cargo-semver-checks"),
            &FAKE_TOOL.replace("@VERSION@", version),
        );
        let archive = format!("cargo-semver-checks-{target}.tar.gz");
        tar(&served.join(&archive), &staging, "cargo-semver-checks");
        let copy = script.replace(pinned, &sha256(&served.join(&archive)));
        assert_ne!(copy, script);
        executable(&root.join(SCRIPT), &copy);
        let package = served.join("persia-0.3.0.crate");
        let packaged = root.join("package");
        std::fs::create_dir_all(packaged.join("persia-0.3.0")).unwrap();
        std::fs::write(packaged.join("persia-0.3.0/public-api.txt"), RELEASED).unwrap();
        std::fs::write(packaged.join("persia-0.3.0/Cargo.toml"), "[package]\n").unwrap();
        tar(&package, &packaged, "persia-0.3.0");
        let tree = Self {
            package: sha256(&package),
            root,
            url: format!(
                "https://github.com/obi1kenobi/cargo-semver-checks/releases/download/v{version}/{archive}"
            ),
        };
        tree.snapshot(RELEASED);
        tree.accepted("");
        Some(tree)
    }

    /// Writes the tree's list of accepted changes, `scripts/semver-accepted.txt`: a header, then `entries`.
    fn accepted(&self, entries: &str) {
        std::fs::write(
            self.root.join(ACCEPTED),
            format!(
                "# Accepted changes of the snapshot.\n#\n# - a comment is no entry\n\n{entries}"
            ),
        )
        .unwrap();
    }

    /// A line of the index for `persia` at `version`: the package of `0.3.0` has the SHA-256 of the one served.
    fn line(&self, version: &str, yanked: bool) -> String {
        let cksum = if version == "0.3.0" {
            self.package.clone()
        } else {
            "0".repeat(64)
        };
        index_line(version, yanked, &cksum)
    }

    /// Writes the tree's snapshot, `crates/persia/public-api.txt`.
    fn snapshot(&self, text: &str) {
        let path = self.root.join("crates/persia/public-api.txt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Serves the index file of `persia` with these lines.
    fn index(&self, lines: &[String]) {
        std::fs::write(self.root.join("served/persia"), lines.join("\n") + "\n").unwrap();
    }

    /// Runs the copy of the script with `args` and the variables `env`: its exit code, standard output and
    /// standard error.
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
            .env("TMPDIR", self.root.join("tmp"))
            .env_remove("SEMVER_TOOLS")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    /// What the script left in `tmp/`, its scratch directory's parent.
    fn scratch(&self) -> Vec<String> {
        std::fs::read_dir(self.root.join("tmp"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    /// What was written to the file `name` of `served/` so far, a line each.
    fn said(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.root.join("served").join(name))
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

#[cfg(unix)]
const INDEX: &str = "https://index.crates.io/pe/rs/persia";
#[cfg(unix)]
const PACKAGE: &str = "https://static.crates.io/crates/persia/persia-0.3.0.crate";
#[cfg(unix)]
const ASKED: &str = "semver-checks -p persia --default-features --features async";

/// The changelog of a tree whose last release is `0.3.0`, with `entries` in its section `[Unreleased]`.
#[cfg(unix)]
fn changelog(entries: &str) -> String {
    format!(
        "# Changelog\n\n## [Unreleased]\n\n### Changed\n\n{entries}\n## [0.3.0] - 2026-12-01\n\n### Changed\n\n\
         - **Breaking** (`persia`): released already, so it declares nothing about the next release.\n\n\
         [Unreleased]: u\n[0.3.0]: v\n"
    )
}

/// The script runs where its interpreter is: CI's Linux and macOS test jobs (bash 3.2 there). The tests that run it
/// are `cfg(unix)`, as those of `scripts/lint.sh` are.
#[cfg(unix)]
#[test]
fn a_released_version_is_checked_as_the_release_its_changelog_declares() {
    let Some(tree) = Tree::new("released") else {
        return;
    };
    // `0.3.0` is released, an older version is too, and a pre-release of the next is yanked.
    tree.index(&[
        tree.line("0.2.0", false),
        tree.line("0.3.0", false),
        tree.line("0.4.0-alpha", true),
    ]);
    let minor = format!("{ASKED} --baseline-version 0.3.0 --release-type minor");
    let major = format!("{ASKED} --baseline-version 0.3.0 --release-type major");
    // No break declared: an entry without the mark, a break of another crate, the mark later in an entry's text, a
    // break under the released section (the tree's changelog has one).
    for entries in [
        "- An addition (`persia`).\n",
        "- **Breaking** (`persia-engine`): a break of the engine alone.\n",
        "- **Breaking** (`persia-engine`, `persia-analysis`; SPEC §7): two other crates.\n",
        "- A change of `persia`. **Breaking** (`persia`): not where an entry starts.\n",
        "  - **Breaking** (`persia`): a line inside an entry, not an entry.\n",
    ] {
        std::fs::remove_file(tree.root.join("served/ran")).ok();
        std::fs::write(tree.root.join("CHANGELOG.md"), changelog(entries)).unwrap();
        let (code, stdout, stderr) = tree.run(&[], &[]);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(0), ""),
            "{entries}: {stdout}"
        );
        assert!(
            stdout.starts_with(
                "semver: persia 0.3.0 is released and [Unreleased] of CHANGELOG.md declares no break of\n"
            ),
            "{entries}: {stdout}"
        );
        assert_eq!(tree.said("ran"), [minor.as_str()], "{entries}");
        // A failure of the tool fails the check, and says how a break passes.
        let (code, stdout, stderr) = tree.run(&[], &[("FAKE_STATUS", "1")]);
        assert_eq!(code, Some(1), "{entries}: {stdout}{stderr}");
        assert_eq!(
            stderr,
            "semver: cargo-semver-checks fails the change (above): it breaks persia's API, and [Unreleased] of \
             CHANGELOG.md declares no break of persia. A break needs an entry `- **Breaking** (`persia`): ...` \
             there, and the release that ships it the version bump docs/stability.md requires\n",
            "{entries}"
        );
    }
    // A break of `persia` declared: alone, first, last or between other crates, with more after the list.
    for entries in [
        "- **Breaking** (`persia`): a break.\n",
        "- **Breaking** (`persia`, `persia-engine`): a break of both.\n",
        "- An addition.\n- **Breaking** (`persia-engine`, `persia`; SPEC §7.4, ADR-0074): a break of both.\n",
    ] {
        std::fs::remove_file(tree.root.join("served/ran")).ok();
        std::fs::write(tree.root.join("CHANGELOG.md"), changelog(entries)).unwrap();
        let (code, stdout, stderr) = tree.run(&[], &[]);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(0), ""),
            "{entries}: {stdout}"
        );
        assert!(
            stdout.starts_with(
                "semver: persia 0.3.0 is released and [Unreleased] of CHANGELOG.md declares a break of\n"
            ),
            "{entries}: {stdout}"
        );
        assert_eq!(tree.said("ran"), [major.as_str()], "{entries}");
    }
    // The archive was downloaded once, and on each run the index read and the release's package downloaded; the
    // scratch directory of each run is gone.
    let log = tree.said("log");
    assert_eq!(log[0], tree.url);
    assert_eq!(log.len(), 1 + (5 * 2 + 3) * 2, "{log:?}");
    for pair in log[1..].chunks(2) {
        assert_eq!(pair, [INDEX, PACKAGE], "{log:?}");
    }
    assert_eq!(tree.scratch(), Vec::<String>::new());
    // Without a changelog the question cannot be answered: nothing runs.
    std::fs::remove_file(tree.root.join("CHANGELOG.md")).unwrap();
    std::fs::remove_file(tree.root.join("served/ran")).ok();
    let (code, stdout, stderr) = tree.run(&[], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(stderr, "semver: CHANGELOG.md is not a file\n");
    assert_eq!(tree.said("ran"), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn a_version_that_is_not_released_is_left_to_the_tool() {
    let Some(tree) = Tree::new("unreleased") else {
        return;
    };
    // A break declared under the released section is not one of the next release.
    std::fs::write(
        tree.root.join("CHANGELOG.md"),
        changelog("- An addition.\n"),
    )
    .unwrap();
    // Not on crates.io; then on it but yanked; then only a version whose name starts with it (`0.3.0-alpha`, `0.3.01`
    // is no version): none of them is a release of `0.3.0`.
    for (lines, said) in [
        (vec![tree.line("0.2.0", false)], "is not on crates.io"),
        (
            vec![tree.line("0.2.0", false), tree.line("0.3.0", true)],
            "is yanked on crates.io",
        ),
        (vec![tree.line("0.3.0-alpha", false)], "is not on crates.io"),
    ] {
        std::fs::remove_file(tree.root.join("served/ran")).ok();
        tree.index(&lines);
        let (code, stdout, stderr) = tree.run(&[], &[]);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(0), ""),
            "{lines:?}: {stdout}"
        );
        assert_eq!(
            stdout,
            format!(
                "semver: persia 0.3.0 {said}: cargo-semver-checks picks the release it compares\n\
                 semver: with, and reads the bump from the two versions\n\
                 semver: crates/persia/public-api.txt is compared with the one of a release only while the \
                 workspace's version is released\n"
            ),
            "{lines:?}"
        );
        assert_eq!(tree.said("ran"), [ASKED], "{lines:?}");
    }
    // Once the release PR is merged and before the release, `[Unreleased]` may declare a break of the next one: the
    // change is checked as a major release.
    std::fs::write(
        tree.root.join("CHANGELOG.md"),
        changelog("- **Breaking** (`persia`): a break of the release after.\n"),
    )
    .unwrap();
    std::fs::remove_file(tree.root.join("served/ran")).ok();
    let (code, stdout, stderr) = tree.run(&[], &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.ends_with(
            "semver: [Unreleased] of CHANGELOG.md declares a break of persia for the release after 0.3.0:\n\
             semver: the change is checked as a major release\n"
        ),
        "{stdout}"
    );
    assert_eq!(tree.said("ran"), [format!("{ASKED} --release-type major")]);
    // A failure of the tool fails the check: the release does not carry the bump its breaks need (with nothing
    // declared in `[Unreleased]`, as in the release PR).
    std::fs::write(
        tree.root.join("CHANGELOG.md"),
        changelog("- An addition.\n"),
    )
    .unwrap();
    let (code, _, stderr) = tree.run(&[], &[("FAKE_STATUS", "1")]);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr,
        "semver: cargo-semver-checks fails the change (above): it breaks persia's API without the version bump \
         docs/stability.md requires\n"
    );
}

#[cfg(unix)]
#[test]
fn an_index_that_cannot_be_read_or_does_not_list_the_crate_runs_nothing() {
    let Some(tree) = Tree::new("index") else {
        return;
    };
    // No index file: `curl -f` fails.
    let (code, stdout, stderr) = tree.run(&[], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(stderr, format!("semver: could not read {INDEX}\n"));
    // An answer that is not the crate's index (a page of another crate, an error page).
    std::fs::write(tree.root.join("served/persia"), "<html>not found</html>\n").unwrap();
    let (code, _, stderr) = tree.run(&[], &[]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.starts_with(&format!("semver: {INDEX} does not list the crate persia: ")),
        "{stderr}"
    );
    assert_eq!(tree.said("ran"), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn a_download_that_is_not_the_pinned_tool_is_refused_and_nothing_is_kept() {
    let Some(tree) = Tree::new("download") else {
        return;
    };
    tree.index(&[tree.line("0.3.0", false)]);
    let archive = tree.url.rsplit('/').next().unwrap().to_owned();
    let served = tree.root.join("served").join(&archive);
    let original = std::fs::read(&served).unwrap();
    let mut bytes = original.clone();
    bytes.push(0);
    std::fs::write(&served, bytes).unwrap();
    let kept = || -> Vec<String> {
        let tools = tree.root.join("target/tools");
        let mut kept: Vec<String> = std::fs::read_dir(&tools)
            .map(|d| {
                d.map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        kept.sort();
        kept
    };
    for command in [&[][..], &["tool"]] {
        let (code, stdout, stderr) = tree.run(command, &[]);
        assert_eq!(
            (code, stdout.as_str()),
            (Some(1), ""),
            "{command:?}: {stderr}"
        );
        assert!(
            stderr.starts_with(&format!(
                "semver: {} is not the cargo-semver-checks with SHA-256 ",
                tree.url
            )),
            "{command:?}: {stderr}"
        );
        assert!(kept().is_empty(), "{command:?}: {:?}", kept());
    }
    // The pinned archive: `tool` prints the binary, unpacked under the tools directory, and keeps the archive.
    std::fs::write(&served, &original).unwrap();
    let (code, stdout, stderr) = tree.run(&["tool"], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    let version = constant(&read(SCRIPT), "SEMVER_CHECKS_VERSION").to_owned();
    assert_eq!(
        stdout,
        format!("target/tools/cargo-semver-checks-{version}/cargo-semver-checks\n")
    );
    assert_eq!(
        kept(),
        [format!("cargo-semver-checks-{version}"), archive.clone()]
    );
    // A binary that does not say it is the pinned version is not run, and not left under the tools directory.
    let (code, stdout, stderr) = tree.run(&[], &[("FAKE_VERSION", "0.0.1")]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "is not version {version}: cargo-semver-checks 0.0.1"
        )),
        "{stderr}"
    );
    assert_eq!(tree.said("ran"), Vec::<String>::new());
    let unpacked = std::fs::read_dir(tree.root.join("target/tools"))
        .unwrap()
        .count();
    assert_eq!(unpacked, 2, "{:?}", kept());
    // Another tools directory, and an argument that is no command.
    let (code, stdout, stderr) = tree.run(&["tool"], &[("SEMVER_TOOLS", "elsewhere")]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stdout.starts_with("elsewhere/cargo-semver-checks-"),
        "{stdout}"
    );
    let (code, stdout, stderr) = tree.run(&["check"], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(stderr, "semver: usage: scripts/semver.sh [tool]\n");
}

/// `RELEASED` with `line` removed (it must be there) and the lines `added`.
#[cfg(unix)]
fn edited(line: &str, added: &[&str]) -> String {
    let mut text = String::from(RELEASED);
    if !line.is_empty() {
        let at = text
            .find(&format!("\n{line}\n"))
            .unwrap_or_else(|| panic!("no line `{line}`"));
        text.replace_range(at + 1..=at + line.len() + 1, "");
    }
    for add in added {
        text.push_str(add);
        text.push('\n');
    }
    text
}

/// What the script says when the snapshot check finds nothing that breaks.
#[cfg(unix)]
const KEPT: &str = "semver: crates/persia/public-api.txt keeps every line of the one of persia 0.3.0 on crates.io, and adds \
     no variant\nsemver: or field where that one shows neither #[non_exhaustive] nor private fields\n";

/// What the script says when the snapshot check finds nothing that breaks besides the lines the list accepted.
#[cfg(unix)]
const KEPT_OTHER: &str = "semver: crates/persia/public-api.txt keeps every other line of the one of persia 0.3.0 on \
     crates.io, and adds no\nsemver: variant or field where that one shows neither #[non_exhaustive] nor private fields\n";

/// What the script says on standard error when the snapshot check fails a change nothing declares.
#[cfg(unix)]
const SNAPSHOT_FAILURE: &str = "semver: the public-API snapshot breaks persia's API (above), and [Unreleased] of \
     CHANGELOG.md declares no break of persia. A break needs an entry `- **Breaking** (`persia`): ...` there, and the \
     release that ships it the version bump docs/stability.md requires. A change that breaks no caller (a renamed \
     parameter, a function made `const`, a new rendering) is accepted instead by an entry in \
     scripts/semver-accepted.txt\n";

/// The snapshot check's report of the breaking `lines` (`- ...`, `+ ...`).
#[cfg(unix)]
fn report(lines: &[&str]) -> String {
    format!(
        "semver: crates/persia/public-api.txt against the one of persia 0.3.0 on crates.io: lines of the release \
         that are gone or\nsemver: changed (-), and variants or fields added where the release shows neither \
         #[non_exhaustive] nor\nsemver: private fields (+):\n{}",
        lines
            .iter()
            .flat_map(|l| ["semver:   ", l, "\n"])
            .collect::<String>()
    )
}

/// ROADMAP 10.5.29: the snapshot of the tree against the one in the release's package. A change that keeps every line
/// of the release, and adds no variant where the release has no `#[non_exhaustive]`, passes; any other fails unless
/// `[Unreleased]` declares a break of `persia`, and then passes with the same report. The tool runs either way.
#[cfg(unix)]
#[allow(clippy::too_many_lines)] // one table of passing changes, one of failing ones, each run the same way
#[test]
fn the_snapshot_fails_a_removed_or_changed_line_of_the_release_unless_a_break_is_declared() {
    let Some(tree) = Tree::new("snapshot") else {
        return;
    };
    tree.index(&[tree.line("0.2.0", false), tree.line("0.3.0", false)]);
    let undeclared = changelog("- An addition.\n");
    let declared = changelog("- **Breaking** (`persia`): a break.\n");
    let minor = format!("{ASKED} --baseline-version 0.3.0 --release-type minor");
    let major = format!("{ASKED} --baseline-version 0.3.0 --release-type major");
    let kept = KEPT;
    // Changes that break no caller: the same lines in another order, another header, an added method, a variant
    // added to a `#[non_exhaustive]` enum, a field added to a `#[non_exhaustive]` variant, a new enum with its
    // variants, a new field of a struct with private fields (more in ROADMAP 10.5.33's test).
    let mut shuffled: Vec<&str> = RELEASED.lines().collect();
    shuffled.reverse();
    let passing = [
        shuffled.join("\n") + "\n",
        RELEASED.replace("# (`just public-api`)", "# (another header)"),
        edited("", &["pub fn persia::Document::len(&self) -> usize"]),
        edited("", &["pub variant persia::Fallback::On"]),
        edited(
            "",
            &["pub variant field persia::Filter::Range::lower: persia::FilterValue"],
        ),
        edited(
            "",
            &[
                "pub enum persia::Mode",
                "pub variant persia::Mode::Fast",
                "pub variant persia::Mode::Slow { .. }",
            ],
        ),
        edited("", &["pub field persia::Document::extra: u8"]),
    ];
    for (n, here) in passing.iter().enumerate() {
        tree.snapshot(here);
        std::fs::write(tree.root.join("CHANGELOG.md"), &undeclared).unwrap();
        std::fs::remove_file(tree.root.join("served/ran")).ok();
        let (code, stdout, stderr) = tree.run(&[], &[]);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{n}: {stdout}");
        assert!(stdout.ends_with(kept), "{n}: {stdout}");
        assert_eq!(tree.said("ran"), [minor.as_str()], "{n}");
    }
    // Changes that break a caller, with the lines the check reports for each: a removed method, a changed signature,
    // a removed re-export (its lines are gone), a variant added to an exhaustive enum (plain, generic, or itself
    // `#[non_exhaustive]`), a field added to a variant without `#[non_exhaustive]`, and a variant and a variant's
    // field of the release that changed (only their old lines: they are not added).
    let failing: [(String, &[&str]); 8] = [
        (
            edited(
                "pub fn persia::Document::insert_extra(&mut self, name: &str, value: persia::Value)",
                &[],
            ),
            &[
                "- pub fn persia::Document::insert_extra(&mut self, name: &str, value: persia::Value)",
            ],
        ),
        (
            edited(
                "pub fn persia::Document::new() -> persia::Document",
                &["pub fn persia::Document::new(id: u64) -> persia::Document"],
            ),
            &["- pub fn persia::Document::new() -> persia::Document"],
        ),
        (
            edited("pub variant persia::Order::Asc", &[]).replace("pub enum persia::Order\n", ""),
            &[
                "- pub enum persia::Order",
                "- pub variant persia::Order::Asc",
            ],
        ),
        (
            edited(
                "",
                &[
                    "pub variant persia::Order::Desc",
                    "#[non_exhaustive] pub variant persia::Order::Up",
                ],
            ),
            &[
                "+ #[non_exhaustive] pub variant persia::Order::Up",
                "+ pub variant persia::Order::Desc",
            ],
        ),
        (
            edited("", &["pub variant persia::Blob::Stored(persia::BlobRef)"]),
            &["+ pub variant persia::Blob::Stored(persia::BlobRef)"],
        ),
        (
            edited(
                "",
                &["pub variant field persia::SortKey::Field::missing: persia::Missing"],
            ),
            &["+ pub variant field persia::SortKey::Field::missing: persia::Missing"],
        ),
        (
            edited(
                "pub variant persia::Blob::Path(std::path::PathBuf)",
                &["pub variant persia::Blob::Path(std::string::String)"],
            ),
            &["- pub variant persia::Blob::Path(std::path::PathBuf)"],
        ),
        (
            edited(
                "pub variant field persia::SortKey::Field::order: persia::Order",
                &["pub variant field persia::SortKey::Field::order: u8"],
            ),
            &["- pub variant field persia::SortKey::Field::order: persia::Order"],
        ),
    ];
    let failure = SNAPSHOT_FAILURE;
    for (here, lines) in &failing {
        let report = report(lines);
        tree.snapshot(here);
        // Not declared: the check fails, after the tool has run too.
        std::fs::write(tree.root.join("CHANGELOG.md"), &undeclared).unwrap();
        std::fs::remove_file(tree.root.join("served/ran")).ok();
        let (code, stdout, stderr) = tree.run(&[], &[]);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(1), failure),
            "{lines:?}: {stdout}"
        );
        assert!(stdout.ends_with(&report), "{lines:?}: {stdout}");
        assert_eq!(tree.said("ran"), [minor.as_str()], "{lines:?}");
        // And when the tool fails as well, both say so.
        let (code, _, stderr) = tree.run(&[], &[("FAKE_STATUS", "1")]);
        assert_eq!(code, Some(1));
        assert!(
            stderr.starts_with(failure)
                && stderr.ends_with("version bump docs/stability.md requires\n")
                && stderr.lines().count() == 2,
            "{lines:?}: {stderr}"
        );
        // Declared: the same report, and the change passes.
        std::fs::write(tree.root.join("CHANGELOG.md"), &declared).unwrap();
        std::fs::remove_file(tree.root.join("served/ran")).ok();
        let (code, stdout, stderr) = tree.run(&[], &[]);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(0), ""),
            "{lines:?}: {stdout}"
        );
        assert!(
            stdout.ends_with(&format!(
                "{report}semver: [Unreleased] of CHANGELOG.md declares a break of persia: they pass\n"
            )),
            "{lines:?}: {stdout}"
        );
        assert_eq!(tree.said("ran"), [major.as_str()], "{lines:?}");
    }
    assert_eq!(tree.scratch(), Vec::<String>::new());
}

/// The release's package is what the index names: one that is not there, is not the bytes the index's SHA-256 names,
/// or holds no snapshot stops the check, and so does a snapshot missing from the tree or an index line without the
/// SHA-256. Nothing is left in the scratch directory.
#[cfg(unix)]
#[test]
fn the_snapshot_of_the_release_comes_from_the_package_the_index_names() {
    let Some(tree) = Tree::new("package") else {
        return;
    };
    std::fs::write(
        tree.root.join("CHANGELOG.md"),
        changelog("- An addition.\n"),
    )
    .unwrap();
    let served = tree.root.join("served/persia-0.3.0.crate");
    let original = std::fs::read(&served).unwrap();
    let stops = |said: &str| {
        let (code, _, stderr) = tree.run(&[], &[]);
        assert_eq!((code, stderr.as_str()), (Some(1), said));
        assert_eq!(tree.said("ran"), Vec::<String>::new(), "{said}");
    };
    // An index line without the SHA-256.
    tree.index(&[tree.line("0.3.0", false).replace(&tree.package, "")]);
    stops(&format!(
        "semver: {INDEX} gives no SHA-256 (`cksum`) for the package of persia 0.3.0\n"
    ));
    tree.index(&[tree.line("0.3.0", false)]);
    // Another package than the index names.
    let mut bytes = original.clone();
    bytes.push(0);
    std::fs::write(&served, bytes).unwrap();
    stops(&format!(
        "semver: {PACKAGE} is not the package with the SHA-256 {} that {INDEX} lists\n",
        tree.package
    ));
    // No package.
    std::fs::remove_file(&served).unwrap();
    stops(&format!("semver: could not download {PACKAGE}\n"));
    // A package without a snapshot, which the index names.
    let packaged = tree.root.join("package");
    std::fs::remove_file(packaged.join("persia-0.3.0/public-api.txt")).unwrap();
    tar(&served, &packaged, "persia-0.3.0");
    tree.index(&[index_line("0.3.0", false, &sha256(&served))]);
    stops(&format!(
        "semver: {PACKAGE} holds no persia-0.3.0/public-api.txt to compare crates/persia/public-api.txt with\n"
    ));
    // The tree without its snapshot.
    std::fs::write(&served, &original).unwrap();
    tree.index(&[tree.line("0.3.0", false)]);
    std::fs::remove_file(tree.root.join("crates/persia/public-api.txt")).unwrap();
    stops("semver: crates/persia/public-api.txt is not a file\n");
    assert_eq!(tree.scratch(), Vec::<String>::new());
}

/// The snapshot travels in `persia`'s package (Cargo's default, with no `include` or `exclude`), and the release's
/// package is where the check of ROADMAP 10.5.29 reads the release's snapshot from.
#[test]
fn the_snapshot_is_part_of_the_package_of_persia() {
    let manifest = read("crates/persia/Cargo.toml");
    for key in ["include", "exclude"] {
        assert!(
            !manifest.lines().any(|l| l.trim_start().starts_with(key)),
            "crates/persia/Cargo.toml sets `{key}`: the package must keep public-api.txt (scripts/semver.sh reads it \
             from the release's)"
        );
    }
    let script = read(SCRIPT);
    assert_eq!(constant(&script, "SNAPSHOT"), crate::public_api::SNAPSHOT);
    assert_eq!(
        constant(&script, "CRATES"),
        "https://static.crates.io/crates"
    );
}

/// The stale-entry report's first two lines (standard error).
#[cfg(unix)]
const STALE: &str = "semver: scripts/semver-accepted.txt has entries this change does not need (below): an entry is \
     a line the change\nsemver: removes from the release's snapshot and the line it adds in its place. Remove them\n";

/// ROADMAP 10.5.32: a change of the snapshot that breaks no caller (a renamed parameter, a function made `const`, a
/// new rendering) passes with its entry in `scripts/semver-accepted.txt` and no declaration; the same change without
/// the entry fails; and an entry the change does not need fails, declared or not.
#[cfg(unix)]
#[allow(clippy::too_many_lines)] // one change after another, each run the same way
#[test]
fn an_accepted_change_passes_without_a_declaration_and_a_stale_entry_fails() {
    let Some(tree) = Tree::new("accepted") else {
        return;
    };
    tree.index(&[tree.line("0.3.0", false)]);
    let undeclared = changelog("- An addition.\n");
    let declared = changelog("- **Breaking** (`persia`): a break.\n");
    let minor = format!("{ASKED} --baseline-version 0.3.0 --release-type minor");
    let major = format!("{ASKED} --baseline-version 0.3.0 --release-type major");
    let old = "pub fn persia::Document::insert_extra(&mut self, name: &str, value: persia::Value)";
    let renamed =
        "pub fn persia::Document::insert_extra(&mut self, key: &str, value: persia::Value)";
    let entry = format!("- {old}\n+ {renamed}\n");
    let accepts = |pairs: &[(&str, &str)]| {
        let mut said = String::from(
            "semver: scripts/semver-accepted.txt accepts these lines of the release, each replaced by the line \
             after it:\n",
        );
        said.extend(
            pairs
                .iter()
                .map(|(minus, plus)| format!("semver:   - {minus}\nsemver:   + {plus}\n")),
        );
        said
    };
    let kept = KEPT_OTHER;
    let run = |changelog: &str| {
        std::fs::write(tree.root.join("CHANGELOG.md"), changelog).unwrap();
        std::fs::remove_file(tree.root.join("served/ran")).ok();
        tree.run(&[], &[])
    };

    // A renamed parameter without its entry fails.
    tree.snapshot(&edited(old, &[renamed]));
    let (code, stdout, stderr) = run(&undeclared);
    assert_eq!(
        (code, stderr.as_str()),
        (Some(1), SNAPSHOT_FAILURE),
        "{stdout}"
    );
    assert!(
        stdout.ends_with(&report(&[&format!("- {old}")])),
        "{stdout}"
    );
    assert_eq!(tree.said("ran"), [minor.as_str()]);
    // With its entry it passes, without a declaration, and the run says what the list accepted.
    tree.accepted(&entry);
    let (code, stdout, stderr) = run(&undeclared);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.ends_with(&(accepts(&[(old, renamed)]) + kept)),
        "{stdout}"
    );
    assert_eq!(tree.said("ran"), [minor.as_str()]);

    // Several entries, with comments and blank lines between them: a renamed parameter, a function made `const`, a
    // new rendering of a line.
    let new = "pub fn persia::Document::new() -> persia::Document";
    let constant = "pub const fn persia::Document::new() -> persia::Document";
    let plain = "pub struct persia::Legacy";
    let rendered = "pub struct persia::Legacy { /* private fields */ }";
    tree.snapshot(
        &RELEASED
            .replace(old, renamed)
            .replace(new, constant)
            .replace(&format!("{plain}\n"), &format!("{rendered}\n")),
    );
    tree.accepted(&format!(
        "# A renamed parameter.\n{entry}\n# Made `const`.\n- {new}\n+ {constant}\n\n# A new rendering.\n- {plain}\n\
         + {rendered}\n# The end.\n"
    ));
    let (code, stdout, stderr) = run(&undeclared);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.ends_with(&(accepts(&[(old, renamed), (new, constant), (plain, rendered)]) + kept)),
        "{stdout}"
    );

    // An accepted change beside a break: the break alone is reported, and fails until it is declared.
    tree.snapshot(&edited(new, &[]).replace(old, renamed));
    tree.accepted(&entry);
    let (code, stdout, stderr) = run(&undeclared);
    assert_eq!(
        (code, stderr.as_str()),
        (Some(1), SNAPSHOT_FAILURE),
        "{stdout}"
    );
    assert!(
        stdout.ends_with(&(accepts(&[(old, renamed)]) + &report(&[&format!("- {new}")]))),
        "{stdout}"
    );
    let (code, stdout, stderr) = run(&declared);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(tree.said("ran"), [major.as_str()]);

    // An entry accepts the gone line only, never an added variant or field: a variant of an exhaustive enum, and a
    // field of a struct whose fields are all public, renamed with an entry each, still fail on the added line.
    for (minus, plus) in [
        (
            "pub variant persia::Order::Asc",
            "pub variant persia::Order::Ascending",
        ),
        (
            "pub field persia::Correction::original: alloc::string::String",
            "pub field persia::Correction::source: alloc::string::String",
        ),
    ] {
        tree.snapshot(&edited(minus, &[plus]));
        tree.accepted(&format!("- {minus}\n+ {plus}\n"));
        let (code, stdout, stderr) = run(&undeclared);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(1), SNAPSHOT_FAILURE),
            "{plus}: {stdout}"
        );
        assert!(
            stdout.ends_with(&(accepts(&[(minus, plus)]) + &report(&[&format!("+ {plus}")]))),
            "{plus}: {stdout}"
        );
        let (code, stdout, stderr) = run(&declared);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{plus}: {stdout}");
    }

    // Stale entries: the release line is not gone (the change was undone, or the line is no line of the release),
    // or its replacement is not added (another one, or a line the release has already). Each fails, declared or not,
    // and the tool runs.
    let not_removed = "semver:     (the change does not remove this line of the release)\n";
    let not_added = "semver:     (the change does not add this line)\n";
    let other = "pub fn persia::Document::insert_extra(&mut self, k: &str, value: persia::Value)";
    let stale: [(String, String, String, &str); 5] = [
        // The change undone: the tree is the release.
        (
            RELEASED.to_owned(),
            entry.clone(),
            format!("semver:   - {old}\nsemver:   + {renamed}\n{not_removed}{not_added}"),
            "",
        ),
        // A release line that is no line of the release, beside a needed entry.
        (
            edited(old, &[renamed]),
            format!("{entry}- pub fn persia::Gone()\n+ {renamed}\n"),
            format!("semver:   - pub fn persia::Gone()\nsemver:   + {renamed}\n{not_removed}"),
            "",
        ),
        // Another replacement than the tree's: its release line is a break too.
        (
            edited(old, &[renamed]),
            format!("- {old}\n+ {other}\n"),
            format!("semver:   - {old}\nsemver:   + {other}\n{not_added}"),
            old,
        ),
        // A replacement the release has already.
        (
            edited(old, &[renamed]),
            format!("- {old}\n+ {new}\n"),
            format!("semver:   - {old}\nsemver:   + {new}\n{not_added}"),
            old,
        ),
        // A release line with its `- ` and the same line as its replacement.
        (
            edited(old, &[renamed]),
            format!("{entry}- {new}\n+ {new}\n"),
            format!("semver:   - {new}\nsemver:   + {new}\n{not_removed}{not_added}"),
            "",
        ),
    ];
    for (here, entries, said, broken) in &stale {
        tree.snapshot(here);
        tree.accepted(entries);
        let (code, stdout, stderr) = run(&undeclared);
        let failure = if broken.is_empty() {
            String::new()
        } else {
            assert!(
                stdout.ends_with(&report(&[&format!("- {broken}")])),
                "{entries}: {stdout}"
            );
            SNAPSHOT_FAILURE.to_owned()
        };
        assert_eq!(
            (code, stderr.as_str()),
            (Some(1), format!("{STALE}{said}{failure}").as_str()),
            "{entries}: {stdout}"
        );
        assert_eq!(tree.said("ran"), [minor.as_str()], "{entries}");
        let (code, stdout, stderr) = run(&declared);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(1), format!("{STALE}{said}").as_str()),
            "{entries}: {stdout}"
        );
        assert_eq!(tree.said("ran"), [major.as_str()], "{entries}");
    }
    assert_eq!(tree.scratch(), Vec::<String>::new());
}

/// ROADMAP 10.5.32: a list of accepted changes that is not one, or none, is refused before anything is downloaded or
/// read from the network (not even the tool), with the line that is wrong.
#[cfg(unix)]
#[test]
fn a_malformed_list_of_accepted_changes_stops_the_check() {
    let Some(tree) = Tree::new("malformed") else {
        return;
    };
    tree.index(&[tree.line("0.3.0", false)]);
    std::fs::write(
        tree.root.join("CHANGELOG.md"),
        changelog("- An addition.\n"),
    )
    .unwrap();
    // The header of `Tree::accepted` is four lines: the first entry is line 5.
    let without_plus = "a `-` line not followed by the `+` line that replaces it";
    let other = "not `# ...`, `- <line of the release>` or `+ <line that replaces it>`";
    for (entries, line, why) in [
        (
            "+ pub fn persia::f()\n",
            5,
            "a `+` line without the `-` line of the release it replaces",
        ),
        ("- pub fn persia::f()\n", 5, without_plus),
        ("- pub fn persia::f()\n\n# no `+`\n", 5, without_plus),
        (
            "- pub fn persia::f()\n# a comment inside the entry\n+ pub fn persia::g()\n",
            5,
            without_plus,
        ),
        (
            "- pub fn persia::f()\n\n+ pub fn persia::g()\n",
            5,
            without_plus,
        ),
        (
            "- pub fn persia::f()\n- pub fn persia::g()\n+ pub fn persia::h()\n",
            5,
            without_plus,
        ),
        (
            "- pub fn persia::f()\n+ pub fn persia::g()\n+ pub fn persia::h()\n",
            7,
            "a `+` line without the `-` line of the release it replaces",
        ),
        ("pub fn persia::f()\n", 5, other),
        ("- \n+ pub fn persia::f()\n", 5, other),
        ("-pub fn persia::f()\n", 5, other),
        (" - pub fn persia::f()\n", 5, other),
        (
            "- pub fn persia::f()\n+ pub fn persia::g()\n- pub fn persia::f()\n+ pub fn persia::h()\n",
            7,
            "the release line `pub fn persia::f()` is accepted twice",
        ),
    ] {
        tree.accepted(entries);
        std::fs::remove_file(tree.root.join("served/log")).ok();
        let (code, stdout, stderr) = tree.run(&[], &[]);
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (
                Some(1),
                "",
                format!("semver: scripts/semver-accepted.txt:{line}: {why}\n").as_str()
            ),
            "{entries}"
        );
        assert_eq!(
            tree.said("log"),
            Vec::<String>::new(),
            "{entries}: a download"
        );
        assert_eq!(tree.said("ran"), Vec::<String>::new(), "{entries}");
    }
    std::fs::remove_file(tree.root.join(ACCEPTED)).unwrap();
    std::fs::remove_file(tree.root.join("served/log")).ok();
    let (code, stdout, stderr) = tree.run(&[], &[]);
    assert_eq!(tree.said("log"), Vec::<String>::new(), "a download");
    assert_eq!(tree.said("ran"), Vec::<String>::new());
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (
            Some(1),
            "",
            "semver: scripts/semver-accepted.txt is not a file\n"
        )
    );
}

/// ROADMAP 10.5.32: the release PR, whose version is not released yet, empties the list: the release's snapshot will
/// have the lines its entries accept. The tool runs first.
#[cfg(unix)]
#[test]
fn a_version_that_is_not_released_needs_an_empty_list_of_accepted_changes() {
    let Some(tree) = Tree::new("release-pr") else {
        return;
    };
    tree.index(&[tree.line("0.2.0", false)]);
    std::fs::write(
        tree.root.join("CHANGELOG.md"),
        changelog("- An addition.\n"),
    )
    .unwrap();
    tree.accepted("- pub fn persia::f(a: u8)\n+ pub fn persia::f(b: u8)\n");
    let (code, _, stderr) = tree.run(&[], &[]);
    assert_eq!(
        (code, stderr.as_str()),
        (
            Some(1),
            "semver: scripts/semver-accepted.txt has entries, and persia 0.3.0 is not a release on crates.io: the \
             release PR empties the list (docs/releasing.md, step 5), since the release's snapshot has the lines \
             they accept\n"
        )
    );
    assert_eq!(tree.said("ran"), [ASKED]);
    // Comments alone are no entry.
    tree.accepted("# Nothing accepted.\n");
    let (code, _, stderr) = tree.run(&[], &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
}

/// The committed list of accepted changes is in the form the script reads, and agrees with the committed snapshot:
/// each release line it accepts is gone from it, and each replacement is a line of it. (Whether the release has those
/// lines is the `semver` job's to check, with the network.)
#[test]
fn the_committed_list_of_accepted_changes_agrees_with_the_snapshot() {
    let script = read(SCRIPT);
    assert_eq!(constant(&script, "ACCEPTED"), ACCEPTED);
    let list = read(ACCEPTED);
    let snapshot = read(crate::public_api::SNAPSHOT);
    let lines: std::collections::HashSet<&str> = snapshot.lines().collect();
    let mut minus: Option<&str> = None;
    let mut seen = std::collections::HashSet::new();
    for (n, line) in list.lines().enumerate() {
        let at = n + 1;
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(m) = line.strip_prefix("- ") {
            assert!(
                minus.is_none(),
                "{ACCEPTED}:{at}: a `-` line after a `-` line"
            );
            assert!(seen.insert(m), "{ACCEPTED}:{at}: `{m}` twice");
            assert!(
                !lines.contains(m),
                "{ACCEPTED}:{at}: `{m}` is still a line of {}: the entry is stale",
                crate::public_api::SNAPSHOT
            );
            minus = Some(m);
        } else if let Some(p) = line.strip_prefix("+ ") {
            assert!(
                minus.take().is_some(),
                "{ACCEPTED}:{at}: a `+` line without its `-` line"
            );
            assert!(
                lines.contains(p),
                "{ACCEPTED}:{at}: `{p}` is no line of {}: the entry is stale",
                crate::public_api::SNAPSHOT
            );
        } else {
            panic!("{ACCEPTED}:{at}: `{line}` is not `# ...`, `- ...` or `+ ...`");
        }
    }
    assert!(
        minus.is_none(),
        "{ACCEPTED}: a `-` line without its `+` line at the end"
    );
}

/// ROADMAP 10.5.33: a field added to a struct the release shows as buildable (no `#[non_exhaustive]`, no
/// `{ /* private fields */ }`: all its fields public, or a unit struct) fails unless a break is declared; one added to
/// a struct with a private field, or with `#[non_exhaustive]`, passes. A struct of the release rendered before the
/// marker existed counts as buildable, unless an accepted entry replaces its line with the marked one.
#[cfg(unix)]
#[allow(clippy::too_many_lines)] // one table of passing changes, one of failing ones, each run the same way
#[test]
fn a_field_added_to_a_struct_the_release_shows_as_buildable_fails() {
    let Some(tree) = Tree::new("buildable") else {
        return;
    };
    tree.index(&[tree.line("0.3.0", false)]);
    let undeclared = changelog("- An addition.\n");
    let declared = changelog("- **Breaking** (`persia`): a break.\n");
    let run = |changelog: &str| {
        std::fs::write(tree.root.join("CHANGELOG.md"), changelog).unwrap();
        tree.run(&[], &[])
    };
    let legacy = "pub struct persia::Legacy";
    let marked = "pub struct persia::Legacy { /* private fields */ }";
    // Fields that break no caller: added to a struct with private fields, to a `#[non_exhaustive]` one with or
    // without private fields, a new struct with its fields; and a field of `Legacy` once an accepted entry shows that
    // the release's `Legacy` had private fields.
    let passing: [(String, String); 5] = [
        (
            edited("", &["pub field persia::Document::len: u64"]),
            String::new(),
        ),
        (
            edited("", &["pub field persia::Hit::rank: u32"]),
            String::new(),
        ),
        (
            edited("", &["pub field persia::Stats::misses: u64"]),
            String::new(),
        ),
        (
            edited(
                "",
                &[
                    "pub struct persia::Span",
                    "pub field persia::Span::start: u64",
                ],
            ),
            String::new(),
        ),
        (
            edited(legacy, &[marked, "pub field persia::Legacy::id: u64"]),
            format!("- {legacy}\n+ {marked}\n"),
        ),
    ];
    for (here, entries) in &passing {
        tree.snapshot(here);
        tree.accepted(entries);
        let (code, stdout, stderr) = run(&undeclared);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{here}: {stdout}");
        assert!(
            stdout.ends_with(if entries.is_empty() { KEPT } else { KEPT_OTHER }),
            "{here}: {stdout}"
        );
    }
    tree.accepted("");
    // Fields that break a struct literal: added to a struct whose fields are all public (plain or generic), to a unit
    // struct, to `Legacy` without an entry (the release shows it buildable; its line is gone too), and a field of
    // a buildable struct renamed (the old one is gone, the new one added), or retyped (only its old line: it is not
    // added). A field added to a tuple struct changes its line.
    let failing: [(String, &[&str]); 7] = [
        (
            edited(
                "",
                &["pub field persia::Correction::corrected: alloc::string::String"],
            ),
            &["+ pub field persia::Correction::corrected: alloc::string::String"],
        ),
        (
            edited("", &["pub field persia::Pair::right: T"]),
            &["+ pub field persia::Pair::right: T"],
        ),
        (
            edited("", &["pub field persia::Unit::id: u64"]),
            &["+ pub field persia::Unit::id: u64"],
        ),
        (
            edited(legacy, &[marked, "pub field persia::Legacy::id: u64"]),
            &[
                "- pub struct persia::Legacy",
                "+ pub field persia::Legacy::id: u64",
            ],
        ),
        (
            edited(
                "pub field persia::Correction::original: alloc::string::String",
                &["pub field persia::Correction::source: alloc::string::String"],
            ),
            &[
                "- pub field persia::Correction::original: alloc::string::String",
                "+ pub field persia::Correction::source: alloc::string::String",
            ],
        ),
        (
            edited(
                "pub field persia::Correction::original: alloc::string::String",
                &["pub field persia::Correction::original: u8"],
            ),
            &["- pub field persia::Correction::original: alloc::string::String"],
        ),
        (
            edited(
                "pub struct persia::BlobId(_)",
                &["pub struct persia::BlobId(_, u8)"],
            ),
            &["- pub struct persia::BlobId(_)"],
        ),
    ];
    for (here, lines) in &failing {
        tree.snapshot(here);
        let (code, stdout, stderr) = run(&undeclared);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(1), SNAPSHOT_FAILURE),
            "{lines:?}: {stdout}"
        );
        assert!(stdout.ends_with(&report(lines)), "{lines:?}: {stdout}");
        let (code, stdout, stderr) = run(&declared);
        assert_eq!(
            (code, stderr.as_str()),
            (Some(0), ""),
            "{lines:?}: {stdout}"
        );
    }
    // No entry makes a struct buildable: once the release shows `Document` with a private field, nobody can build it,
    // so making its last private field public and adding a field passes, with the entry for its unmarked line.
    tree.snapshot(&edited(
        "pub struct persia::Document { /* private fields */ }",
        &[
            "pub struct persia::Document",
            "pub field persia::Document::len: u64",
        ],
    ));
    tree.accepted(
        "- pub struct persia::Document { /* private fields */ }\n+ pub struct persia::Document\n",
    );
    let (code, stdout, stderr) = run(&undeclared);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(stdout.ends_with(KEPT_OTHER), "{stdout}");
    // An entry that replaces a buildable struct's line with another buildable line keeps it buildable, and one that
    // makes it `#[non_exhaustive]` does not.
    tree.snapshot(&edited(
        legacy,
        &[
            "pub struct persia::Legacy<T>",
            "pub field persia::Legacy::id: u64",
        ],
    ));
    tree.accepted(&format!("- {legacy}\n+ pub struct persia::Legacy<T>\n"));
    let (code, stdout, _) = run(&undeclared);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.ends_with(&report(&["+ pub field persia::Legacy::id: u64"])),
        "{stdout}"
    );
    tree.snapshot(&edited(
        legacy,
        &[
            "#[non_exhaustive] pub struct persia::Legacy",
            "pub field persia::Legacy::id: u64",
        ],
    ));
    tree.accepted(&format!(
        "- {legacy}\n+ #[non_exhaustive] pub struct persia::Legacy\n"
    ));
    let (code, stdout, stderr) = run(&undeclared);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(tree.scratch(), Vec::<String>::new());
}
