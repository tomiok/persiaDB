//! `cargo xtask unicode-tables`: a build whose `unicode-segmentation` or `unicode-normalization` states another
//! Unicode version than `persia_analysis::UNICODE_VERSION` does not compile (ROADMAP 10.5.13, ADR-0025 decision 4).
//!
//! `persia-analysis` checks the two crates in a constant, which only a build with other tables can make fail, and
//! this repository's lockfile never has one. So the command makes such builds, outside the workspace, under
//! `target/unicode-tables/`:
//!
//! - **control**: a probe crate that depends on `crates/persia-analysis` builds, runs, and prints the three table
//!   versions, each the pinned one;
//! - **one probe per crate**: the same probe with a `[patch.crates-io]` to a copy of the locked release whose
//!   `UNICODE_VERSION` line is rewritten. `cargo check` must fail in `persia-analysis`, with the message that names
//!   that crate and not the other's.
//!
//! The probes build offline, with the toolchain that runs xtask, from the sources `cargo metadata` has fetched. The
//! standard library's tables are not checked at build time but reported (`unicode_tables_warning`): the tests
//! `unicode_tables_report` of persia-engine and `unicode_tables_warning` of persia-cli show that, and
//! `just repo-checks` runs them in a probe build as well (`--cfg persia_unicode_report_probe`, ROADMAP 10.5.19).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};

const WORK: &str = "target/unicode-tables";

/// A crate whose tables `persia-analysis` checks when it is compiled.
struct Source {
    /// The crate's name.
    name: &'static str,
    /// How the line of its `src/tables.rs` that states the Unicode version starts.
    version_line: &'static str,
    /// A part of the build error only this crate's check prints.
    message: &'static str,
}

const SOURCES: [Source; 2] = [
    Source {
        name: "unicode-segmentation",
        version_line: "pub const UNICODE_VERSION: (u64, u64, u64) = (",
        message: "`unicode-segmentation` of this build carries",
    },
    Source {
        name: "unicode-normalization",
        version_line: "pub const UNICODE_VERSION: (u8, u8, u8) = (",
        message: "`unicode-normalization` of this build carries",
    },
];

/// A version no Unicode release has.
const MOVED: &str = "99, 0, 0);";

pub fn run(root: &Path) -> Result<bool> {
    let work = root.join(WORK);
    for dir in ["patched", "probes"] {
        let dir = work.join(dir);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        }
    }
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).context("reading Cargo.lock")?;
    let mut problems = Vec::new();

    // Before any probe: `cargo metadata` fetches the locked sources, and the probes build offline.
    let mut sources = Vec::new();
    for source in &SOURCES {
        sources.push((source, source_dir(root, source.name)?));
    }

    let control = probe(root, &work, "control", None, &lock)?;
    let out = cargo(&work, &control, "run")?;
    problems.extend(control_problem(&out));

    for (source, fetched) in sources {
        let patched = work.join("patched").join(source.name);
        copy_dir(&fetched, &patched)?;
        let tables = patched.join("src/tables.rs");
        let text = std::fs::read_to_string(&tables)
            .with_context(|| format!("reading {}", tables.display()))?;
        let moved = move_version(&text, source.version_line)
            .map_err(|why| anyhow::anyhow!("{}: {why}", tables.display()))?;
        std::fs::write(&tables, moved).with_context(|| format!("writing {}", tables.display()))?;
        let dir = probe(
            root,
            &work,
            source.name,
            Some((source.name, &patched)),
            &lock,
        )?;
        let out = cargo(&work, &dir, "check")?;
        problems.extend(
            refusal_problem(
                source,
                &String::from_utf8_lossy(&out.stderr),
                out.status.success(),
            )
            .map(|p| format!("a build with another {}: {p}", source.name)),
        );
    }

    for p in &problems {
        eprintln!("unicode-tables: {p}");
    }
    if problems.is_empty() {
        println!(
            "unicode-tables: persia-analysis builds on the locked tables, and does not compile with a \
             unicode-segmentation or a unicode-normalization at another Unicode version"
        );
    }
    Ok(problems.is_empty())
}

/// Writes the probe crate `name` under `work`, a workspace of its own that depends on `crates/persia-analysis`,
/// with `patch` (a crate and the directory that replaces it) if any, and returns its directory.
fn probe(
    root: &Path,
    work: &Path,
    name: &str,
    patch: Option<(&str, &Path)>,
    lock: &str,
) -> Result<PathBuf> {
    let dir = work.join("probes").join(name);
    std::fs::create_dir_all(dir.join("src"))
        .with_context(|| format!("creating {}", dir.display()))?;
    let mut manifest = format!(
        "[package]\nname = \"unicode-tables-probe\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\npersia-analysis = {{ path = {} }}\n\n[workspace]\n",
        toml::Value::String(path_text(&root.join("crates/persia-analysis"))?)
    );
    if let Some((krate, replacement)) = patch {
        let replacement = toml::Value::String(path_text(replacement)?);
        manifest = format!("{manifest}\n[patch.crates-io]\n{krate} = {{ path = {replacement} }}\n");
    }
    let main = "fn main() {\n    let (major, minor, update) = persia_analysis::UNICODE_VERSION;\n    \
                println!(\"pinned={major}.{minor}.{update}\");\n    \
                for (source, (major, minor, update)) in persia_analysis::UNICODE_TABLES {\n        \
                println!(\"{source}={major}.{minor}.{update}\");\n    }\n}\n";
    // The workspace's lockfile: the probe resolves to the releases this repository builds with, offline.
    for (file, text) in [
        ("Cargo.toml", manifest.as_str()),
        ("src/main.rs", main),
        ("Cargo.lock", lock),
    ] {
        std::fs::write(dir.join(file), text)
            .with_context(|| format!("writing {}", dir.join(file).display()))?;
    }
    Ok(dir)
}

fn path_text(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .with_context(|| format!("{} is not UTF-8", path.display()))
}

/// Runs `cargo <command> --offline` in the probe at `dir`, building into a target directory the probes share.
fn cargo(work: &Path, dir: &Path, command: &str) -> Result<Output> {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
        .args([command, "--offline", "--quiet"])
        .current_dir(dir)
        .env("CARGO_TARGET_DIR", work.join("target"))
        // The probes are judged by the check alone, not by flags of the caller's build.
        .env_remove("RUSTFLAGS")
        .output()
        .with_context(|| format!("running cargo {command} in {}", dir.display()))
}

/// The string field `key` of a package of `cargo metadata`.
fn field<'a>(package: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    package.get(key).and_then(serde_json::Value::as_str)
}

/// The directory of the locked release of the crate `name`, from `cargo metadata` (which fetches it if needed).
fn source_dir(root: &Path, name: &str) -> Result<PathBuf> {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(root)
        .output()
        .context("running cargo metadata")?;
    if !out.status.success() {
        bail!(
            "cargo metadata failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let metadata: serde_json::Value =
        serde_json::from_slice(&out.stdout).context("parsing cargo metadata")?;
    let manifests: Vec<&str> = metadata
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .context("cargo metadata: no packages")?
        .iter()
        .filter(|p| field(p, "name") == Some(name))
        .filter_map(|p| field(p, "manifest_path"))
        .collect();
    let [manifest] = manifests.as_slice() else {
        bail!(
            "expected one locked release of {name}, found {}",
            manifests.len()
        );
    };
    Path::new(manifest)
        .parent()
        .map(Path::to_path_buf)
        .with_context(|| format!("{manifest} has no directory"))
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .with_context(|| format!("copying {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// `tables`, a crate's `src/tables.rs`, with the one line that starts with `version_line` stating [`MOVED`].
fn move_version(tables: &str, version_line: &str) -> Result<String, String> {
    let moved = format!("{version_line}{MOVED}");
    let found: Vec<&str> = tables
        .lines()
        .filter(|l| l.starts_with(version_line))
        .collect();
    match found.as_slice() {
        [line] if *line == moved => Err(format!("the version is already `{MOVED}`")),
        [line] => Ok(tables.replacen(line, &moved, 1)),
        lines => Err(format!(
            "expected one line starting with `{version_line}`, found {}",
            lines.len()
        )),
    }
}

/// What is wrong with the control probe's run: it must build, and print each table at the pinned version.
fn control_problem(out: &Output) -> Option<String> {
    if !out.status.success() {
        return Some(format!(
            "the control probe did not build and run:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut lines = stdout.lines();
    let pinned = lines.next().and_then(|l| l.strip_prefix("pinned="));
    let tables: Vec<(&str, &str)> = lines.filter_map(|l| l.split_once('=')).collect();
    let names: Vec<&str> = tables.iter().map(|(name, _)| *name).collect();
    let at_pinned = tables.iter().all(|(_, version)| Some(*version) == pinned);
    (names != ["unicode-segmentation", "unicode-normalization", "std"] || !at_pinned).then(|| {
        format!("the control probe printed tables that are not the three at the pinned version:\n{stdout}")
    })
}

/// What is wrong with a build against a moved `source`: it must fail in `persia-analysis` with that crate's
/// message, and with no other's (the first check that fails ends the evaluation).
fn refusal_problem(source: &Source, stderr: &str, succeeded: bool) -> Option<String> {
    if succeeded {
        return Some("it compiled".to_owned());
    }
    if !stderr.contains("could not compile `persia-analysis`") {
        return Some(format!("it failed, but not in persia-analysis:\n{stderr}"));
    }
    if !stderr.contains(source.message) {
        return Some(format!(
            "it failed without the message of that crate's check:\n{stderr}"
        ));
    }
    SOURCES
        .iter()
        .find(|other| other.name != source.name && stderr.contains(other.message))
        .map(|other| {
            format!(
                "it failed with the message of {}'s check:\n{stderr}",
                other.name
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{MOVED, SOURCES, move_version, refusal_problem};

    /// A file of the repository, by its path from the root.
    fn read(path: &str) -> String {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    #[test]
    fn exactly_one_version_line_is_rewritten() {
        let line = SOURCES[0].version_line;
        let tables = format!("// tables\n{line}17, 0, 0);\nfn f() {{}}\n");
        assert_eq!(
            move_version(&tables, line).unwrap(),
            format!("// tables\n{line}{MOVED}\nfn f() {{}}\n")
        );
        assert!(move_version("fn f() {}\n", line).is_err());
        assert!(move_version(&format!("{tables}{line}17, 0, 0);\n"), line).is_err());
        // An indented or commented line is not the constant.
        assert!(move_version(&format!("    {line}17, 0, 0);\n"), line).is_err());
        // A release already at the stand-in version would be no change.
        assert!(move_version(&format!("{line}{MOVED}\n"), line).is_err());
    }

    #[test]
    fn a_build_that_passes_or_fails_for_another_reason_is_a_problem() {
        let [segmentation, normalization] = &SOURCES;
        let failed = |message: &str| {
            format!("error[E0080]: {message}\nerror: could not compile `persia-analysis` (lib)\n")
        };
        assert_eq!(
            refusal_problem(segmentation, &failed(segmentation.message), false),
            None
        );
        assert_eq!(
            refusal_problem(normalization, &failed(normalization.message), false),
            None
        );
        assert!(refusal_problem(segmentation, "", true).is_some());
        assert!(refusal_problem(segmentation, &failed(normalization.message), false).is_some());
        assert!(
            refusal_problem(
                segmentation,
                &failed(&format!(
                    "{} {}",
                    segmentation.message, normalization.message
                )),
                false
            )
            .is_some()
        );
        assert!(
            refusal_problem(
                segmentation,
                &format!(
                    "{}\nerror: could not compile `unicode-probe`\n",
                    segmentation.message
                ),
                false
            )
            .is_some()
        );
    }

    /// The requirement of `name` in the root `[workspace.dependencies]`.
    fn requirement(name: &str) -> String {
        let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
        manifest["workspace"]["dependencies"][name]
            .as_str()
            .unwrap_or_else(|| panic!("{name} is not a plain requirement"))
            .to_owned()
    }

    /// The build errors of `persia-analysis` are literals, since a constant cannot format: they name the requirement
    /// the manifest has, and carry the part this command looks for.
    #[test]
    fn the_build_errors_name_the_manifests_requirements() {
        let unicode = read("crates/persia-analysis/src/unicode.rs");
        // The source wraps its literals with `\` line continuations.
        let unicode: String = unicode
            .split("\\\n")
            .map(str::trim_start)
            .collect::<Vec<_>>()
            .join("");
        for source in &SOURCES {
            assert!(unicode.contains(source.message), "no `{}`", source.message);
            let requirement = requirement(source.name);
            let after = unicode.split(source.message).nth(1).unwrap();
            let sentence = after.split("look for").next().unwrap();
            assert!(
                sentence.contains(&format!("This crate requires `{requirement}`")),
                "{}'s build error does not name the requirement `{requirement}`: {sentence}",
                source.name
            );
        }
    }

    /// A caret would admit the next minor release, which is where `unicode-segmentation` moves its tables
    /// (1.14.0 is on Unicode 18.0.0): the requirement holds the crate to one minor release, or to one release.
    #[test]
    fn the_two_crates_are_held_to_the_releases_on_the_pinned_version() {
        let segmentation = requirement("unicode-segmentation");
        assert!(
            segmentation.starts_with('~') && segmentation.matches('.').count() == 2
                || segmentation.starts_with('='),
            "unicode-segmentation = \"{segmentation}\": `~X.Y.Z` or `=X.Y.Z` (ADR-0075 decision 5)"
        );
        let normalization = requirement("unicode-normalization");
        assert!(
            normalization.starts_with('='),
            "unicode-normalization = \"{normalization}\": `=X.Y.Z` (ADR-0075 decision 5)"
        );
    }
}
