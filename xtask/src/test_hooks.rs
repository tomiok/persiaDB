//! `cargo xtask test-hooks`: the lines that run persia-engine's `test-hooks` suites name every one of them
//! (ROADMAP 0.6.15).
//!
//! Nothing in the workspace turns on `persia-engine`'s `test-hooks` feature, so a test or bench target gated on it
//! compiles to nothing (or without its assertions) in `cargo test --workspace`. One line in CI's `test` job and one in
//! the justfile's `test` recipe run them with the feature on, naming each suite with `--test` (or `--bench`) rather
//! than running the whole crate again (ROADMAP 0.6.14). The check fails when
//! - either place has no such line, or more than one: a line is one that runs `cargo test` for persia-engine
//!   (`-p persia-engine`, or a `persia-engine/test-hooks` feature) with `test-hooks` in its features, outside a
//!   comment;
//! - a target of `crates/persia-engine/tests/` or `crates/persia-engine/benches/` whose code (not a comment) names
//!   `feature = "test-hooks"` is not named on a line: `--test <name>` for a test, `--bench <name>` for a bench;
//! - the two lines do not name the same targets;
//! - a line names a target that has no file;
//! - a module file that targets include names `feature = "test-hooks"` in its code.
//!
//! A target is what Cargo discovers there: a top-level `<name>.rs`, or a directory `<name>/` with a `main.rs`, whose
//! files are read whole (`tests/segment/`). Other directories (`support/`, `reference/`) hold modules that targets
//! include with `mod` or `#[path]`. The check does not follow those includes, so it cannot tell which suite a gate in
//! a module belongs to: such a gate goes in the target that includes the module, and the last rule enforces that.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::miri_filters::without_comments;

const ENGINE: &str = "crates/persia-engine";
const CI_PATH: &str = ".github/workflows/ci.yml";
const RECIPE: &str = "test";
const JOB: &str = "test";

/// A target of persia-engine that a `cargo test` line can name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    /// `tests/<name>.rs` or `tests/<name>/main.rs`, named `--test <name>`.
    Test(String),
    /// `benches/<name>.rs` or `benches/<name>/main.rs`, named `--bench <name>`.
    Bench(String),
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Test(name) => write!(f, "--test {name}"),
            Self::Bench(name) => write!(f, "--bench {name}"),
        }
    }
}

impl Target {
    /// Where the target's file would be, relative to the repository root, for a message about one that has none.
    fn place(&self) -> String {
        let (dir, name) = match self {
            Self::Test(name) => ("tests", name),
            Self::Bench(name) => ("benches", name),
        };
        format!("{ENGINE}/{dir}/{name}.rs (or {name}/main.rs)")
    }
}

/// The targets of persia-engine's `tests/` and `benches/`, and which of them are gated on `test-hooks`.
#[derive(Debug, Default)]
pub struct Targets {
    /// Every target with a file.
    pub all: BTreeSet<Target>,
    /// Those whose code names `feature = "test-hooks"`, with the file that names it, relative to the repository root.
    pub gated: BTreeMap<Target, String>,
    /// The module files (under a directory without a `main.rs`) whose code names `feature = "test-hooks"`, relative
    /// to the repository root.
    pub gated_modules: Vec<String>,
}

pub fn run(root: &Path) -> Result<bool> {
    let justfile = std::fs::read_to_string(root.join("justfile")).context("reading justfile")?;
    let ci = std::fs::read_to_string(root.join(CI_PATH))
        .with_context(|| format!("reading {CI_PATH}"))?;
    let targets = engine_targets(root)?;
    let problems = check(&justfile, &ci, &targets);
    for p in &problems {
        eprintln!("test-hooks: {p}");
    }
    if problems.is_empty() {
        let names: Vec<String> = targets.gated.keys().map(ToString::to_string).collect();
        println!(
            "test-hooks: `just test` and CI's test job name the {} suites gated on `test-hooks`: {}",
            targets.gated.len(),
            names.join(" ")
        );
    }
    Ok(problems.is_empty())
}

/// The targets of persia-engine's `tests/` and `benches/` under the repository `root`.
fn engine_targets(root: &Path) -> Result<Targets> {
    let mut targets = Targets::default();
    for (dir, target) in [
        ("tests", Target::Test as fn(String) -> Target),
        ("benches", Target::Bench),
    ] {
        let found = target_files(&root.join(ENGINE).join(dir))?;
        for (name, files) in found.targets {
            let t = target(name);
            for file in files {
                if gated_file(&file)? {
                    targets.gated.insert(t.clone(), shown(root, &file));
                    break;
                }
            }
            targets.all.insert(t);
        }
        for file in found.modules {
            if gated_file(&file)? {
                targets.gated_modules.push(shown(root, &file));
            }
        }
    }
    Ok(targets)
}

/// Whether the source file at `path` names `feature = "test-hooks"` in its code.
fn gated_file(path: &Path) -> Result<bool> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(names_test_hooks(&text))
}

/// `path` relative to the repository `root`, for a message.
fn shown(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// What [`target_files`] finds in a `tests/` or `benches/` directory.
#[derive(Debug, Default)]
struct Found {
    /// The targets Cargo discovers, by name, each with its `.rs` files in path order.
    targets: Vec<(String, Vec<PathBuf>)>,
    /// The `.rs` files under the other directories: modules that targets include.
    modules: Vec<PathBuf>,
}

/// The targets Cargo discovers in `dir` (a top-level `<name>.rs`, or every `.rs` file under a directory `<name>/` that
/// has a `main.rs`), and the module files under its other directories.
fn target_files(dir: &Path) -> Result<Found> {
    let mut found = Found::default();
    for path in sorted_entries(dir)? {
        let Some(name) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        if path.is_dir() {
            if path.join("main.rs").is_file() {
                let mut files = Vec::new();
                rs_files_under(&path, &mut files)?;
                found.targets.push((name, files));
            } else {
                rs_files_under(&path, &mut found.modules)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.targets.push((name, vec![path]));
        }
    }
    Ok(found)
}

/// The `.rs` files under `dir`, at any depth, in path order.
fn rs_files_under(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for path in sorted_entries(dir)? {
        if path.is_dir() {
            rs_files_under(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    Ok(paths)
}

/// Whether Rust source `text` names `feature = "test-hooks"` in its code: whitespace is ignored, and a comment does
/// not count. In practice that is a `cfg`, a `cfg_attr` or a `cfg!`. Literals are kept, since the feature's name in a
/// `cfg` is one, so a raw string or `stringify!` with that text counts too. That makes the check fail with a message
/// naming the file, never pass with a suite left out.
pub fn names_test_hooks(text: &str) -> bool {
    let code: String = without_comments(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    code.contains(r#"feature="test-hooks""#)
}

/// Every problem with the `test-hooks` lines of `justfile` and `ci` (the text of `.github/workflows/ci.yml`), given
/// persia-engine's `targets`.
pub fn check(justfile: &str, ci: &str, targets: &Targets) -> Vec<String> {
    let mut problems = Vec::new();
    let places = [
        (
            format!("`just {RECIPE}`"),
            hooks_lines(recipe_body(justfile, RECIPE)),
        ),
        (format!("CI's {JOB} job"), hooks_lines(job_body(ci, JOB))),
    ];
    for file in &targets.gated_modules {
        problems.push(format!(
            "{file} names `feature = \"test-hooks\"`, but it is a module that targets include, and this check does \
             not follow includes to see which suites need the feature; put the gate in each target file that \
             includes it"
        ));
    }
    let mut named = Vec::new();
    for (place, lines) in &places {
        match lines.as_slice() {
            [line] => named.push((place, line_targets(line))),
            _ => problems.push(format!(
                "{place} has {} lines that run persia-engine's tests with `test-hooks` among their features; expected one, naming \
                 each suite gated on the feature",
                lines.len()
            )),
        }
    }
    for (place, names) in &named {
        for (t, file) in targets.gated.iter().filter(|(t, _)| !names.contains(t)) {
            problems.push(format!(
                "{file} names `feature = \"test-hooks\"` but {place}'s test-hooks line does not name `{t}`, so it \
                 runs without the feature in every run; add `{t}` to that line"
            ));
        }
        for t in names.difference(&targets.all) {
            problems.push(format!(
                "{place}'s test-hooks line names `{t}`, and there is no {}",
                t.place()
            ));
        }
    }
    if let [(a, a_names), (b, b_names)] = named.as_slice() {
        for (one, ones, other, others) in [(a, a_names, b, b_names), (b, b_names, a, a_names)] {
            for t in ones.difference(others) {
                problems.push(format!(
                    "{one}'s test-hooks line names `{t}` and {other}'s does not: the two lines must name the same \
                     targets"
                ));
            }
        }
    }
    problems
}

/// The body of the justfile recipe `name`: the lines after its header, up to the first non-blank line that is not
/// indented. A header may take parameters (`test *args:`).
fn recipe_body<'a>(justfile: &'a str, name: &str) -> Vec<&'a str> {
    justfile
        .lines()
        .skip_while(|l| !is_header(l, name))
        .skip(1)
        .take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t']))
        .collect()
}

fn is_header(line: &str, name: &str) -> bool {
    let Some(rest) = line.strip_prefix(name) else {
        return false;
    };
    // `test:` or `test args:`, not `test-slow:` or a `test := …` variable.
    let rest = rest.trim_end();
    rest == ":" || (rest.starts_with(' ') && rest.ends_with(':') && !rest.contains(":="))
}

/// The lines of the job `name` under `jobs:` in a GitHub Actions workflow: from its key, two spaces in, to the next
/// line indented two spaces or less.
fn job_body<'a>(workflow: &'a str, name: &str) -> Vec<&'a str> {
    let key = format!("  {name}:");
    let indent = |l: &str| l.len() - l.trim_start().len();
    workflow
        .lines()
        .skip_while(|l| l.trim_end() != key)
        .skip(1)
        .take_while(|l| l.trim().is_empty() || indent(l) > 2)
        .collect()
}

/// The commands among `lines` (a recipe line, or a step's `run:` value) that run `cargo test` with persia-engine's
/// `test-hooks` on: `-p persia-engine` (or `--package`) with `test-hooks`, or `persia-engine/test-hooks`. Comments,
/// whole-line or trailing, are left out.
fn hooks_lines(lines: Vec<&str>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            let l = without_trailing_comment(l.trim());
            let l = l.strip_prefix("- ").unwrap_or(l).trim_start();
            let l = l.strip_prefix("run:").unwrap_or(l).trim();
            l.trim_matches(['"', '\'']).trim_start_matches('@')
        })
        .filter(|l| !l.is_empty())
        .filter(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            words.windows(2).any(|w| w == ["cargo", "test"]) && engine_hooks(&words)
        })
        .map(str::to_owned)
        .collect()
}

/// `line` up to its comment: a `#` that starts the line or follows whitespace starts one, in sh and in YAML alike. A
/// `#` inside quotes is not told apart; no cargo line has one.
fn without_trailing_comment(line: &str) -> &str {
    let mut prev = None;
    for (i, c) in line.char_indices() {
        if c == '#' && prev.is_none_or(char::is_whitespace) {
            return line.get(..i).map_or(line, str::trim_end);
        }
        prev = Some(c);
    }
    line
}

/// Whether `words` turn on persia-engine's `test-hooks`: `persia-engine/test-hooks`, or `test-hooks` on a line that
/// selects the package `persia-engine` (the `persia` crate has a `test-hooks` feature of its own).
fn engine_hooks(words: &[&str]) -> bool {
    let engine = words
        .windows(2)
        .any(|w| matches!(w, [flag, "persia-engine"] if *flag == "-p" || *flag == "--package"))
        || words.contains(&"--package=persia-engine");
    features(words)
        .iter()
        .any(|f| *f == "persia-engine/test-hooks" || (engine && *f == "test-hooks"))
}

/// The features `--features a,b`, `--features=a` and `-F a` turn on, as written (`crate/feature` included).
fn features<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let value = match *w {
            "--features" | "-F" => words.get(i + 1).copied(),
            _ => w.strip_prefix("--features="),
        };
        out.extend(value.into_iter().flat_map(|v| v.split(',')));
    }
    out
}

/// The targets a line names: `--test <name>`, `--test=<name>`, and the same with `--bench`.
fn line_targets(line: &str) -> BTreeSet<Target> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut out = BTreeSet::new();
    for (i, w) in words.iter().enumerate() {
        let (flag, name) = match w.split_once('=') {
            Some((flag, name)) => (flag, Some(name)),
            None => (*w, words.get(i + 1).copied()),
        };
        let Some(name) = name.filter(|n| !n.starts_with('-')) else {
            continue;
        };
        match flag {
            "--test" => out.insert(Target::Test(name.to_owned())),
            "--bench" => out.insert(Target::Bench(name.to_owned())),
            _ => continue,
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const JUSTFILE: &str = r"# Unit + property tests
test:
    cargo test --workspace
    # a comment that names cargo test -p persia-engine --features test-hooks --test commented_out
    cargo test -p persia-engine --features test-hooks --test a --test b --bench c

    cargo test -p persia-docs

test-slow:
    cargo test -p persia-engine --features test-hooks,slow --test a
";

    const CI_YML: &str = r"jobs:
  lint:
    steps:
      - run: cargo test -p persia-engine --features test-hooks --test in_lint
  test:
    strategy:
      matrix:
        os: [ubuntu-latest]
    steps:
      - run: cargo test --workspace
      # cargo test -p persia-engine --features test-hooks --test commented_out
      - run: cargo test -p persia-engine --features test-hooks --test b --bench c --test a

      - run: cargo test -p persia-docs
  test-windows:
    steps:
      - run: cargo test -p persia-engine --features test-hooks --test windows_only
";

    fn test(stem: &str) -> Target {
        Target::Test(stem.to_owned())
    }

    fn bench(stem: &str) -> Target {
        Target::Bench(stem.to_owned())
    }

    /// `a`, `b` and the bench `c` gated; `plain` and the bench `d` not.
    fn targets() -> Targets {
        Targets {
            all: [test("a"), test("b"), test("plain"), bench("c"), bench("d")].into(),
            gated: [
                (test("a"), "crates/persia-engine/tests/a.rs".to_owned()),
                (test("b"), "crates/persia-engine/tests/b.rs".to_owned()),
                (bench("c"), "crates/persia-engine/benches/c.rs".to_owned()),
            ]
            .into(),
            gated_modules: Vec::new(),
        }
    }

    /// `text` with the first `from` replaced by `to`, which must change it.
    fn edit(text: &str, from: &str, to: &str) -> String {
        assert!(text.contains(from), "{from:?} is not in the text");
        text.replacen(from, to, 1)
    }

    #[test]
    fn lines_that_name_every_gated_target_pass() {
        assert_eq!(check(JUSTFILE, CI_YML, &targets()), Vec::<String>::new());
    }

    #[test]
    fn reads_the_test_recipe_and_the_test_job_only() {
        let just = hooks_lines(recipe_body(JUSTFILE, "test"));
        assert_eq!(
            just,
            ["cargo test -p persia-engine --features test-hooks --test a --test b --bench c"]
        );
        let ci = hooks_lines(job_body(CI_YML, "test"));
        assert_eq!(
            ci,
            ["cargo test -p persia-engine --features test-hooks --test b --bench c --test a"]
        );
        assert_eq!(
            line_targets(&just[0]),
            [test("a"), test("b"), bench("c")].into()
        );
    }

    #[test]
    fn a_gated_file_missing_from_one_line_fails() {
        let just = edit(JUSTFILE, " --test b --bench c\n", " --bench c\n");
        let problems = check(&just, CI_YML, &targets());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("crates/persia-engine/tests/b.rs")
                    && p.contains("`just test`")
                    && p.contains("`--test b`")),
            "{problems:#?}"
        );
        assert!(
            problems.iter().any(|p| p.contains(
                "CI's test job's test-hooks line names `--test b` and `just test`'s does not"
            )),
            "{problems:#?}"
        );
        let ci = edit(CI_YML, " --bench c --test a\n", " --test a\n");
        let problems = check(JUSTFILE, &ci, &targets());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("crates/persia-engine/benches/c.rs")
                    && p.contains("CI's test job")
                    && p.contains("`--bench c`")),
            "{problems:#?}"
        );
    }

    #[test]
    fn a_gated_file_missing_from_both_lines_fails_for_each() {
        let mut gated = targets();
        gated.all.insert(test("new"));
        gated
            .gated
            .insert(test("new"), "crates/persia-engine/tests/new.rs".to_owned());
        let problems = check(JUSTFILE, CI_YML, &gated);
        let about_new: Vec<_> = problems
            .iter()
            .filter(|p| p.contains("crates/persia-engine/tests/new.rs"))
            .collect();
        assert_eq!(about_new.len(), 2, "{problems:#?}");
        assert!(about_new[0].contains("`just test`") && about_new[1].contains("CI's test job"));
    }

    #[test]
    fn lines_that_differ_fail_even_when_both_name_every_gated_target() {
        let just = edit(JUSTFILE, "--bench c\n", "--bench c --test plain\n");
        let problems = check(&just, CI_YML, &targets());
        assert_eq!(
            problems,
            [
                "`just test`'s test-hooks line names `--test plain` and CI's test job's does not: the two lines must \
              name the same targets"
            ]
        );
    }

    #[test]
    fn a_missing_or_doubled_line_fails() {
        let just = edit(
            JUSTFILE,
            "    cargo test -p persia-engine --features test-hooks --test a --test b --bench c\n",
            "",
        );
        let problems = check(&just, CI_YML, &targets());
        assert!(
            problems[0].starts_with("`just test` has 0 lines"),
            "{problems:#?}"
        );
        let ci = edit(
            CI_YML,
            "      - run: cargo test -p persia-docs\n",
            "      - run: cargo test -p persia-engine --features=test-hooks --test a\n",
        );
        let problems = check(JUSTFILE, &ci, &targets());
        assert!(
            problems[0].starts_with("CI's test job has 2 lines"),
            "{problems:#?}"
        );
    }

    #[test]
    fn a_trailing_comment_names_no_target() {
        for line in [
            "cargo test -p persia-engine --features test-hooks --test a # --test b",
            "cargo test -p persia-engine --features test-hooks --test a\t#--test b",
            "- run: cargo test -p persia-engine --features test-hooks --test a  # --bench b",
            "cargo test -p persia-engine --features test-hooks --test a#b",
        ] {
            let lines = hooks_lines(vec![line]);
            assert_eq!(lines.len(), 1, "{line}");
            let expected = if line.ends_with("a#b") { "a#b" } else { "a" };
            assert_eq!(line_targets(&lines[0]), [test(expected)].into(), "{line}");
        }
        // A gated target named only in a trailing comment is not named.
        let just = edit(JUSTFILE, " --test b --bench c\n", " --bench c # --test b\n");
        let problems = check(&just, CI_YML, &targets());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("`just test`") && p.contains("`--test b`")),
            "{problems:#?}"
        );
    }

    #[test]
    fn a_gated_module_fails() {
        let mut gated = targets();
        gated
            .gated_modules
            .push("crates/persia-engine/tests/support/ahead.rs".to_owned());
        let problems = check(JUSTFILE, CI_YML, &gated);
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(
            problems[0].starts_with(
                "crates/persia-engine/tests/support/ahead.rs names `feature = \"test-hooks\"`, but it is a module"
            ),
            "{problems:#?}"
        );
    }

    #[test]
    fn a_target_without_a_file_fails() {
        let just = edit(JUSTFILE, "--bench c\n", "--bench c --test gone\n");
        let ci = edit(CI_YML, "--test a\n", "--test a --test gone\n");
        let problems = check(&just, &ci, &targets());
        assert_eq!(problems.len(), 2, "{problems:#?}");
        assert!(problems.iter().all(|p| {
            p.contains("there is no crates/persia-engine/tests/gone.rs (or gone/main.rs)")
        }));
    }

    #[test]
    fn reads_each_spelling_of_features_and_targets() {
        for line in [
            "cargo test -p persia-engine --features test-hooks --test a",
            "cargo test -p persia-engine --features=test-hooks --test=a",
            "cargo test -p persia-engine -F slow,test-hooks --test a",
            "cargo test --features persia-engine/test-hooks --test a",
            "@cargo test -p persia-engine --features test-hooks --test a",
        ] {
            let lines = hooks_lines(vec![line]);
            assert_eq!(lines.len(), 1, "{line}");
            assert_eq!(line_targets(&lines[0]), [test("a")].into(), "{line}");
        }
        for line in [
            "cargo test -p persia-engine --features slow --test a",
            "cargo build -p persia-engine --features test-hooks",
            "cargo test -p persia --features test-hooks --test x",
            "cargo test --workspace --features test-hooks --test x",
            "cargo test --features persia/test-hooks --test x",
            "# cargo test -p persia-engine --features test-hooks --test a",
        ] {
            assert!(hooks_lines(vec![line]).is_empty(), "{line}");
        }
    }

    #[test]
    fn a_recipe_header_is_its_name_alone() {
        let justfile = "test-slow:\n    cargo test -p persia-engine --features test-hooks --test x\ntest := \"v\"\n";
        assert_eq!(recipe_body(justfile, "test"), Vec::<&str>::new());
        let justfile =
            "test *args:\n    cargo test -p persia-engine --features test-hooks --test x\n";
        assert_eq!(recipe_body(justfile, "test").len(), 1);
    }

    #[test]
    fn a_feature_named_in_code_gates_a_file_and_one_in_a_comment_does_not() {
        for code in [
            "#![cfg(feature = \"test-hooks\")]",
            "#[cfg(all(test, feature=\"test-hooks\"))] fn f() {}",
            "#[cfg_attr(not(feature =\n  \"test-hooks\"), ignore)] fn f() {}",
            "fn f() { if cfg!(feature = \"test-hooks\") {} }",
        ] {
            assert!(names_test_hooks(code), "{code}");
        }
        for text in [
            "// run with --features test-hooks: #[cfg(feature = \"test-hooks\")]",
            "/// `#[cfg(feature = \"test-hooks\")]`\nfn f() {}",
            "/* #![cfg(feature = \"test-hooks\")] */",
            "#![cfg(feature = \"test-hooks-later\")]",
            "#![cfg(feature = \"slow\")]",
        ] {
            assert!(!names_test_hooks(text), "{text}");
        }
    }

    /// A directory with a `main.rs` is a target whose files are read whole; another directory holds modules, not
    /// targets, and a gated one is listed apart; benches are found as tests are.
    #[test]
    fn finds_file_and_directory_targets_and_their_gates() {
        let root =
            std::env::temp_dir().join(format!("persia-xtask-test-hooks-{}", std::process::id()));
        let engine = root.join(ENGINE);
        let write = |path: &str, text: &str| {
            let path = engine.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let gate = "#![cfg(feature = \"test-hooks\")]\n";
        write(
            "tests/plain.rs",
            "// feature = \"test-hooks\" in a comment\n",
        );
        write("tests/flat.rs", gate);
        write("tests/nested/main.rs", "mod inner;\n");
        write("tests/nested/inner/deep.rs", gate);
        write("tests/support/mod.rs", gate);
        write("tests/support/plain.rs", "pub fn f() {}\n");
        write("tests/reference/model/deep.rs", gate);
        write("benches/timed.rs", gate);
        write("benches/support/shared.rs", gate);
        let found = engine_targets(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let found = found.unwrap();
        assert_eq!(
            found.all,
            [test("flat"), test("nested"), test("plain"), bench("timed")].into()
        );
        assert_eq!(
            found.gated,
            [
                (
                    test("flat"),
                    "crates/persia-engine/tests/flat.rs".to_owned()
                ),
                (
                    test("nested"),
                    "crates/persia-engine/tests/nested/inner/deep.rs".to_owned()
                ),
                (
                    bench("timed"),
                    "crates/persia-engine/benches/timed.rs".to_owned()
                ),
            ]
            .into()
        );
        assert_eq!(
            found.gated_modules,
            [
                "crates/persia-engine/tests/reference/model/deep.rs",
                "crates/persia-engine/tests/support/mod.rs",
                "crates/persia-engine/benches/support/shared.rs",
            ]
        );
    }

    /// The repository as it is passes (ROADMAP 0.6.15's [T]), and the check sees the suites 0.6.14 named.
    #[test]
    fn the_repository_passes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask is one level below the root");
        let justfile = std::fs::read_to_string(root.join("justfile")).unwrap();
        let ci = std::fs::read_to_string(root.join(CI_PATH)).unwrap();
        let targets = engine_targets(root).unwrap();
        for stem in ["fst_checks_counted", "search_counters", "read_ahead_errors"] {
            assert!(targets.gated.contains_key(&test(stem)), "{stem}");
        }
        assert_eq!(check(&justfile, &ci, &targets), Vec::<String>::new());
    }
}
