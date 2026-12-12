//! `cargo xtask miri-filters`: `just miri`'s test filters still select the tests they were written for
//! (ROADMAP 0.6.9).
//!
//! Each `cargo miri test` line of the `miri` recipe in the justfile is parsed (with its `{{ var }}`s expanded), and
//! the same targets are listed natively with `cargo test <targets> -- --list`: Miri builds the same test binaries,
//! so the names are the same unless code is gated on `cfg(miri)`. A line with filters or skips must therefore target
//! packages without `cfg(miri)` in their sources (a test under `cfg_attr(miri, ignore)` would count as selected
//! here and not run there). libtest matches filters and `--skip`s as substrings of the full test name. The check
//! fails when
//! - a line selects no test at all,
//! - a filter selects no test (a renamed module would drop it from Miri without an error), or
//! - a `--skip` does not match exactly one of the tests the line selects: none means it is stale, more than one means
//!   it also skips a test it does not name, maybe one added later that Miri should run;
//! - a test the line runs (selected, not skipped) needs the file system, which Miri's isolation rejects
//!   (ROADMAP 0.6.13): a `proptest!` test or a `TestRunner` with proptest's default failure persistence (it calls
//!   `getcwd` before the first case and aborts the whole test binary under Miri), or a direct use of `std::fs`, `File`
//!   or `tempfile`. Found by reading the sources of the line's `--lib` and `--test` targets ([`fs_tests`]), matched to
//!   test names by module path and function name; a test that reaches the file system through a helper is not found.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

const RECIPE: &str = "miri";

/// One `cargo miri test` line of the recipe.
#[derive(Debug, PartialEq, Eq)]
pub struct MiriRun {
    /// The line as written, for messages.
    pub line: String,
    /// The arguments between `test` and `--`: packages and targets.
    pub targets: Vec<String>,
    /// Positional arguments after `--`: a test runs if its name contains any of them (all if there are none).
    pub filters: Vec<String>,
    /// `--skip` arguments after `--`.
    pub skips: Vec<String>,
}

pub fn run(root: &Path) -> Result<bool> {
    let justfile = std::fs::read_to_string(root.join("justfile")).context("reading justfile")?;
    let runs = parse_recipe(&justfile)?;
    let mut ok = true;
    for run in &runs {
        let tests = list_tests(root, &run.targets)?;
        let mut problems = check(run, &tests);
        let mut needs_fs = Vec::new();
        for (dir, file) in target_sources(root, &run.targets)? {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            needs_fs.extend(fs_tests(&text, &module_of(&dir, &file)));
        }
        problems.extend(fs_problems(run, &tests, &needs_fs));
        if !run.filters.is_empty() || !run.skips.is_empty() {
            for package in packages(&run.targets) {
                if let Some(file) = miri_cfg_in(&root.join("crates").join(package))? {
                    problems.push(format!(
                        "{} uses cfg(miri): the native test list may not be what Miri runs, so the filters \
                         and skips of this line cannot be checked",
                        file.display()
                    ));
                }
            }
        }
        for p in &problems {
            eprintln!("just miri: {p}\n  in: {}", run.line);
        }
        ok &= problems.is_empty();
        println!(
            "just miri: {} of {} tests left after filters and skips: {}",
            selected(run, &tests)
                .iter()
                .filter(|t| !run.skips.iter().any(|s| t.contains(s.as_str())))
                .count(),
            tests.len(),
            run.line
        );
    }
    Ok(ok)
}

/// The tests of `targets`, by full name, as `cargo test <targets> -- --list` prints them.
fn list_tests(root: &Path, targets: &[String]) -> Result<Vec<String>> {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .current_dir(root)
        .arg("test")
        .arg("--quiet")
        .args(targets)
        .args(["--", "--list", "--format", "terse"])
        .output()
        .context("running cargo test --list")?;
    if !out.status.success() {
        bail!(
            "cargo test {} -- --list failed:\n{}",
            targets.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(parse_list(&String::from_utf8_lossy(&out.stdout)))
}

/// The packages `-p <name>` / `--package <name>` in `targets`.
fn packages(targets: &[String]) -> Vec<&str> {
    targets
        .windows(2)
        .filter_map(|w| match w {
            [flag, name] if flag == "-p" || flag == "--package" => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

/// The first `.rs` file under `dir` whose code depends on `cfg(miri)`, if any.
fn miri_cfg_in(dir: &Path) -> Result<Option<std::path::PathBuf>> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .collect::<Result<_, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            if let Some(found) = miri_cfg_in(&path)? {
                return Ok(Some(found));
            }
        } else if path.extension().is_some_and(|e| e == "rs")
            && uses_miri_cfg(&std::fs::read_to_string(&path)?)
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Whether Rust source `text` has a `cfg(miri)` predicate (`cfg(miri)`, `cfg_attr(miri, …)`, `not(miri)`, `any(…,
/// miri)`) in its code: comments and string or char literals do not count, whitespace is ignored.
pub fn uses_miri_cfg(text: &str) -> bool {
    let code: String = code_only(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    ["(miri)", "(miri,", ",miri)", ",miri,"]
        .iter()
        .any(|p| code.contains(p))
}

/// `text` with comments (line, nested block, doc) and string, raw string and char literals replaced by a space.
/// A lexer only as deep as that needs: an unterminated comment or literal runs to the end of the text.
fn code_only(text: &str) -> String {
    strip(text, true)
}

/// `text` with its comments (line, nested block, doc) replaced by a space and its string, raw string and char literals
/// kept, for a check that reads a literal in code (`feature = "test-hooks"`, ROADMAP 0.6.15) but not one in a comment.
pub fn without_comments(text: &str) -> String {
    strip(text, false)
}

/// `text` with its comments replaced by a space, and its literals too when `literals`: [`code_only`] and
/// [`without_comments`].
fn strip(text: &str, literals: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(c) = at(i) {
        let next = at(i + 1);
        let ident = |j: Option<usize>| {
            j.and_then(at)
                .is_some_and(|p| p.is_alphanumeric() || p == '_')
        };
        // `r` starts a raw string on its own or after a lone `b` or `c` (`br"…"`, `cr"…"`), not inside `xr"…"`.
        let lone_b_or_c =
            matches!(i.checked_sub(1).and_then(at), Some('b' | 'c')) && !ident(i.checked_sub(2));
        let may_start_raw = !ident(i.checked_sub(1)) || lone_b_or_c;
        let end = match (c, next) {
            ('/', Some('/')) => (i..=n).find(|&j| at(j).is_none_or(|c| c == '\n')),
            ('/', Some('*')) => {
                let mut depth = 0usize;
                let mut j = i;
                loop {
                    match (at(j), at(j + 1)) {
                        (None, _) => break Some(j),
                        (Some('/'), Some('*')) => (depth, j) = (depth + 1, j + 2),
                        (Some('*'), Some('/')) if depth == 1 => break Some(j + 2),
                        (Some('*'), Some('/')) => (depth, j) = (depth - 1, j + 2),
                        _ => j += 1,
                    }
                }
            }
            ('r', Some('"' | '#')) if may_start_raw => {
                let hashes = (i + 1..=n).take_while(|&j| at(j) == Some('#')).count();
                let open = i + 1 + hashes;
                if at(open) == Some('"') {
                    let closes = |j: usize| {
                        at(j) == Some('"') && (1..=hashes).all(|k| at(j + k) == Some('#'))
                    };
                    (open + 1..=n)
                        .find(|&j| at(j).is_none() || closes(j))
                        .map(|j| (j + 1 + hashes).min(n))
                } else {
                    None
                }
            }
            ('"', _) => {
                let mut j = i + 1;
                loop {
                    match at(j) {
                        None => break Some(j),
                        Some('\\') => j += 2,
                        Some('"') => break Some(j + 1),
                        Some(_) => j += 1,
                    }
                }
            }
            // A char literal (`'"'`, `'\''`); anything else after `'` is a lifetime or a label, which is code.
            ('\'', Some('\\')) => (i + 3..=n)
                .find(|&j| at(j).is_none_or(|c| c == '\''))
                .map(|j| j + 1),
            ('\'', Some(_)) if at(i + 2) == Some('\'') => Some(i + 3),
            _ => None,
        };
        if let Some(end) = end {
            let end = end.max(i + 1);
            // Every arm above that is not a literal starts at `/`.
            if literals || c == '/' {
                out.push(' ');
            } else {
                out.extend(chars.get(i..end.min(n)).unwrap_or_default());
            }
            i = end;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Test names from `--list --format terse` output (`<name>: test` per test; benches and other lines are not tests).
pub fn parse_list(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|l| l.strip_suffix(": test"))
        .map(str::to_owned)
        .collect()
}

/// The tests `run` would execute, before its skips.
fn selected<'a>(run: &MiriRun, tests: &'a [String]) -> Vec<&'a String> {
    tests
        .iter()
        .filter(|t| run.filters.is_empty() || run.filters.iter().any(|f| t.contains(f.as_str())))
        .collect()
}

/// What is wrong with `run` given the tests its targets hold; empty if nothing.
pub fn check(run: &MiriRun, tests: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    let selected = selected(run, tests);
    if selected.is_empty() {
        problems.push(format!("selects none of the {} tests", tests.len()));
    }
    for f in &run.filters {
        if !tests.iter().any(|t| t.contains(f.as_str())) {
            problems.push(format!("filter `{f}` selects no test"));
        }
    }
    for s in &run.skips {
        let hits: Vec<&&String> = selected.iter().filter(|t| t.contains(s.as_str())).collect();
        match hits.as_slice() {
            [_] => {}
            [] => problems.push(format!("`--skip {s}` matches no selected test")),
            many => problems.push(format!(
                "`--skip {s}` matches {} tests, name one: {}",
                many.len(),
                many.iter()
                    .map(|t| t.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
    problems
}

/// A test function whose code needs the file system, which Miri's isolation rejects: a `proptest!` test or a
/// `TestRunner` with proptest's default failure persistence (it calls `getcwd` before the first case), or a direct use
/// of `std::fs`, `File` or `tempfile`.
#[derive(Debug, PartialEq, Eq)]
pub struct FsTest {
    /// The module path of the file it is in (`segment::read::fst_check`; empty for a crate or test root).
    pub module: String,
    /// The function's name.
    pub name: String,
    /// Why it needs the file system.
    pub reason: &'static str,
}

/// The functions of Rust source `text` (in module `module`) that need the file system (see [`FsTest`]). Found in the
/// code alone (comments and literals stripped). A `proptest!` block or a function that sets `failure_persistence:
/// None` is fine. Known limit: a test that reaches the file system through a helper it calls is not found.
pub fn fs_tests(text: &str, module: &str) -> Vec<FsTest> {
    let code: Vec<char> = code_only(text).chars().collect();
    let mut found = Vec::new();
    let mut push = |name: String, reason| {
        if !found.iter().any(|f: &FsTest| f.name == name) {
            found.push(FsTest {
                module: module.to_owned(),
                name,
                reason,
            });
        }
    };
    // `proptest!` blocks: every function declared in one.
    for start in macro_calls(&code, "proptest!") {
        let Some((open, close)) = delimited(&code, start) else {
            continue;
        };
        let inside = code.get(open..close).unwrap_or_default();
        let block: String = inside.iter().collect();
        if squeezed(&block).contains("failure_persistence:None") {
            continue;
        }
        for (name, _) in fns(inside) {
            push(
                name,
                "is a `proptest!` test, whose failure persistence calls `getcwd`",
            );
        }
    }
    // Functions whose own body builds a `TestRunner` or touches the file system.
    for (name, at) in fns(&code) {
        let Some((open, close)) = body(&code, at) else {
            continue;
        };
        let body = squeezed(
            &code
                .get(open..close)
                .unwrap_or_default()
                .iter()
                .collect::<String>(),
        );
        let runner = [
            "TestRunner::new(",
            "TestRunner::default(",
            "TestRunner::new_with_rng(",
        ]
        .iter()
        .any(|p| body.contains(p));
        if runner && !body.contains("failure_persistence:None") {
            push(
                name,
                "builds a proptest `TestRunner`, whose failure persistence calls `getcwd`",
            );
        } else if [
            "std::fs::",
            "tempfile::",
            "File::open(",
            "File::create(",
            "fs::read",
            "fs::write",
        ]
        .iter()
        .any(|p| body.contains(p))
        {
            push(name, "uses the file system");
        }
    }
    found
}

/// `text` without whitespace, so patterns match however the code is formatted.
fn squeezed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where each call of macro `name` (`proptest!`, also as `proptest::proptest!`) ends: just after its `!`.
fn macro_calls(code: &[char], name: &str) -> Vec<usize> {
    let pat: Vec<char> = name.chars().collect();
    (0..code.len())
        .filter(|&i| {
            code.get(i..i + pat.len()) == Some(&pat[..])
                && !i
                    .checked_sub(1)
                    .and_then(|j| code.get(j))
                    .is_some_and(|&c| is_ident(c))
        })
        .map(|i| i + pat.len())
        .collect()
}

/// The first `{…}`, `(…)` or `[…]` group at or after `from`: the positions just inside it, or `None` if it is not
/// closed. Literals and comments are already gone, so brackets are code.
fn delimited(code: &[char], from: usize) -> Option<(usize, usize)> {
    let open = (from..code.len()).find(|&i| matches!(code.get(i), Some('{' | '(' | '[')))?;
    let mut depth = 0usize;
    for (i, &c) in code.iter().enumerate().skip(open) {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open + 1, i));
                }
            }
            _ => {}
        }
    }
    None
}

/// The body of the function whose `fn` keyword is at `at`: inside the first `{…}` after its signature, or `None` for a
/// declaration without one (`fn f();` in a trait).
fn body(code: &[char], at: usize) -> Option<(usize, usize)> {
    let brace = (at..code.len()).find(|&i| matches!(code.get(i), Some('{' | ';')))?;
    if code.get(brace) == Some(&';') {
        return None;
    }
    delimited(code, brace)
}

/// Each `fn <name>` in `code`, with where its `fn` keyword is.
fn fns(code: &[char]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for i in 0..code.len() {
        let boundary = |j: Option<usize>| j.and_then(|j| code.get(j)).is_none_or(|&c| !is_ident(c));
        let keyword = code.get(i..i + 2) == Some(&['f', 'n'][..])
            && boundary(i.checked_sub(1))
            && code.get(i + 2).is_some_and(|c| c.is_whitespace());
        if keyword {
            let name: String = code
                .get(i + 2..)
                .unwrap_or_default()
                .iter()
                .skip_while(|c| c.is_whitespace())
                .take_while(|&&c| is_ident(c))
                .collect();
            if !name.is_empty() {
                out.push((name, i));
            }
        }
    }
    out
}

/// The module path of `file` under `root` (a crate's `src/` or a test target's directory): `a/b.rs` and `a/b/mod.rs`
/// are `a::b`; `lib.rs`, `main.rs` and a test target's own file are the root (empty).
fn module_of(root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file).with_extension("");
    let mut parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts
        .last()
        .is_some_and(|p| p == "mod" || p == "lib" || p == "main")
    {
        parts.pop();
    }
    parts.join("::")
}

/// The source files of a line's targets, each with its root: `--lib` is the crate's `src/`, `--test <t>` is
/// `tests/<t>.rs` and `tests/<t>/`, no target selector is all of them; `--doc` alone has none (doctests are not
/// matched here).
fn target_sources(
    root: &Path,
    targets: &[String],
) -> Result<Vec<(std::path::PathBuf, std::path::PathBuf)>> {
    let mut out = Vec::new();
    let lib = targets.iter().any(|t| t == "--lib");
    let tests: Vec<&str> = targets
        .windows(2)
        .filter_map(|w| match w {
            [flag, name] if flag == "--test" => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let any = !lib && tests.is_empty() && !targets.iter().any(|t| t == "--doc");
    for package in packages(targets) {
        let crate_dir = root.join("crates").join(package);
        if lib || any {
            let src = crate_dir.join("src");
            for f in rs_files(&src)? {
                out.push((src.clone(), f));
            }
        }
        let test_dir = crate_dir.join("tests");
        let names: Vec<String> = if any {
            rs_files_shallow(&test_dir)?
        } else {
            tests.iter().map(|t| (*t).to_owned()).collect()
        };
        for t in names {
            let file = test_dir.join(format!("{t}.rs"));
            if file.is_file() {
                // Its own root: the target's root module, an empty path.
                out.push((file.clone(), file.clone()));
            }
            let dir = test_dir.join(&t);
            if dir.is_dir() {
                for f in rs_files(&dir)? {
                    out.push((dir.clone(), f));
                }
            }
        }
    }
    Ok(out)
}

/// Every `.rs` file under `dir` (none if it does not exist), sorted.
fn rs_files(dir: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    if !dir.is_dir() {
        return Ok(out);
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .collect::<Result<_, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            out.extend(rs_files(&path)?);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(out)
}

/// The test target names of `dir` (`tests/<name>.rs` and `tests/<name>/main.rs`).
fn rs_files_shallow(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if !dir.is_dir() {
        return Ok(out);
    }
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        if path.extension().is_some_and(|e| e == "rs") || path.join("main.rs").is_file() {
            out.extend(stem);
        }
    }
    out.sort();
    Ok(out)
}

/// The tests `run` would execute (selected, not skipped) that are in `fs_tests`: by name, under the function's
/// module.
pub fn fs_problems(run: &MiriRun, tests: &[String], fs_tests: &[FsTest]) -> Vec<String> {
    let mut problems = Vec::new();
    for t in selected(run, tests) {
        if run.skips.iter().any(|s| t.contains(s.as_str())) {
            continue;
        }
        let hit = fs_tests.iter().find(|f| {
            let in_module = f.module.is_empty() || t.starts_with(&format!("{}::", f.module));
            in_module && (t.as_str() == f.name || t.ends_with(&format!("::{}", f.name)))
        });
        if let Some(f) = hit {
            problems.push(format!(
                "`{t}` {} and Miri's isolation has no file system: `--skip {}` it",
                f.reason, f.name
            ));
        }
    }
    problems
}

/// The `cargo … miri test` lines of the `miri` recipe, with `{{ var }}`s expanded from the justfile's
/// `name := "value"` assignments. A variable assigned another way (a backtick command) must not appear after
/// `test`, where it would change what is selected.
pub fn parse_recipe(justfile: &str) -> Result<Vec<MiriRun>> {
    let vars: Vec<(&str, &str)> = justfile
        .lines()
        .filter_map(|l| l.split_once(":="))
        .filter_map(|(name, value)| {
            let value = value.trim();
            let quoted = value.strip_prefix('"')?.strip_suffix('"')?;
            // One string literal only: `"a" + "b"` is not a value this parser can expand.
            if quoted.contains('"') {
                return None;
            }
            Some((name.trim(), quoted))
        })
        .collect();
    let header = format!("{RECIPE}:");
    let body = justfile
        .lines()
        .skip_while(|l| l.trim_end() != header)
        .skip(1)
        // A recipe body may hold blank lines; it ends at the first non-blank line that is not indented.
        .take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t']));
    let mut runs = Vec::new();
    for raw in body {
        let line = raw.trim();
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(test_at) = words.windows(2).position(|w| w == ["miri", "test"]) else {
            continue;
        };
        let after = words.get(test_at + 2..).unwrap_or_default().join(" ");
        let expanded = expand(&after, &vars).with_context(|| format!("in: {line}"))?;
        let words: Vec<&str> = expanded.split_whitespace().collect();
        let (targets, args) =
            words
                .iter()
                .position(|w| *w == "--")
                .map_or((words.as_slice(), &[][..]), |at| {
                    (
                        words.get(..at).unwrap_or_default(),
                        words.get(at + 1..).unwrap_or_default(),
                    )
                });
        let mut run = MiriRun {
            line: line.to_owned(),
            targets: targets.iter().map(|w| (*w).to_owned()).collect(),
            filters: Vec::new(),
            skips: Vec::new(),
        };
        let mut args = args.iter().copied();
        while let Some(a) = args.next() {
            match a {
                "--skip" => {
                    let s = args
                        .next()
                        .with_context(|| format!("`--skip` without a name in: {line}"))?;
                    run.skips.push(s.to_owned());
                }
                flag if flag.starts_with('-') => {
                    bail!("unexpected test argument `{flag}` in: {line}")
                }
                filter => run.filters.push(filter.to_owned()),
            }
        }
        runs.push(run);
    }
    if runs.is_empty() {
        bail!("justfile: no `cargo miri test` lines in recipe `{RECIPE}`");
    }
    Ok(runs)
}

/// `text` with each `{{ name }}` replaced by its value.
fn expand(text: &str, vars: &[(&str, &str)]) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        let (name, tail) = after.split_once("}}").context("unclosed `{{`")?;
        let name = name.trim();
        let value = vars
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| *v)
            .with_context(|| format!("`{{{{ {name} }}}}` is not a quoted justfile variable"))?;
        out.push_str(before);
        out.push_str(value);
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JUSTFILE: &str = r#"nightly := `cat .github/nightly-toolchain`

other:
    cargo +{{ nightly }} miri test -p not-this

# comment
miri:
    cargo +{{ nightly }} miri test -p a --lib

    @cargo +{{ nightly }} miri test -p b --lib -- mod_a:: mod_b {{ skips }}
    echo not a test line
    cargo +{{ nightly }} miri test -p c --doc --

skips := "--skip slow_one --skip other_slow"
after:
    cargo +{{ nightly }} miri test -p not-this-either
"#;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| (*s).to_owned()).collect()
    }

    fn run(filters: &[&str], skips: &[&str]) -> MiriRun {
        MiriRun {
            line: String::new(),
            targets: Vec::new(),
            filters: names(filters),
            skips: names(skips),
        }
    }

    #[test]
    fn parses_only_the_miri_recipe_and_expands_variables() {
        let runs = parse_recipe(JUSTFILE).unwrap();
        assert_eq!(runs.len(), 3, "the blank line does not end the recipe");
        assert_eq!(runs[0].targets, names(&["-p", "a", "--lib"]));
        assert!(runs[0].filters.is_empty() && runs[0].skips.is_empty());
        assert_eq!(runs[1].targets, names(&["-p", "b", "--lib"]));
        assert_eq!(runs[1].filters, names(&["mod_a::", "mod_b"]));
        assert_eq!(runs[1].skips, names(&["slow_one", "other_slow"]));
        // A trailing `--` separates nothing: it is neither a target nor a filter.
        assert_eq!(runs[2].targets, names(&["-p", "c", "--doc"]));
        assert!(runs[2].filters.is_empty() && runs[2].skips.is_empty());
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        assert!(parse_recipe("miri:\n    echo nothing\n").is_err());
        assert!(parse_recipe("miri:\n    cargo miri test -p a -- {{ missing }}\n").is_err());
        assert!(parse_recipe("miri:\n    cargo miri test -p a -- --exact x\n").is_err());
        assert!(parse_recipe("miri:\n    cargo miri test -p a -- --skip\n").is_err());
        assert!(parse_recipe("miri:\n    cargo miri test -p a -- {{ x\n").is_err());
        let concatenated = "v := \"a\" + \"b\"\nmiri:\n    cargo miri test -p a -- {{ v }}\n";
        assert!(
            parse_recipe(concatenated).is_err(),
            "only a single string literal expands"
        );
    }

    #[test]
    fn parses_list_output() {
        let out = "a::b: test\nc: test\nsome_bench: bench\n\n2 tests, 1 benchmark\n";
        assert_eq!(parse_list(out), names(&["a::b", "c"]));
    }

    #[test]
    fn accepts_filters_and_skips_that_match_as_named() {
        let tests = names(&["m::one", "m::two", "n::three", "other"]);
        assert_eq!(
            check(&run(&["m::", "n::"], &["two", "three"]), &tests),
            Vec::<String>::new()
        );
        assert_eq!(check(&run(&[], &["other"]), &tests), Vec::<String>::new());
    }

    #[test]
    fn a_filter_that_selects_nothing_fails() {
        let tests = names(&["m::one", "n::two"]);
        let problems = check(&run(&["m::", "renamed::"], &[]), &tests);
        assert_eq!(problems, ["filter `renamed::` selects no test"]);
        assert_eq!(
            check(&run(&["gone"], &[]), &tests).len(),
            2,
            "no test selected at all"
        );
    }

    #[test]
    fn a_skip_must_match_exactly_one_selected_test() {
        let tests = names(&["m::flip_a", "m::flip_b", "n::kept"]);
        let stale = check(&run(&["m::"], &["renamed"]), &tests);
        assert_eq!(stale, ["`--skip renamed` matches no selected test"]);
        // A test outside the filters is not run anyway, so skipping it is stale too.
        assert_eq!(check(&run(&["m::"], &["kept"]), &tests).len(), 1);
        let wide = check(&run(&["m::"], &["flip"]), &tests);
        assert_eq!(
            wide,
            ["`--skip flip` matches 2 tests, name one: m::flip_a, m::flip_b"]
        );
    }

    #[test]
    fn finds_miri_cfgs_and_packages() {
        for gated in [
            "#[cfg(miri)]",
            "#[cfg_attr(miri, ignore = \"slow\")]",
            "#[cfg(not( miri ))]",
            "#[cfg(any(test, miri))]",
            "cfg!(miri)",
            // Code after each kind of comment or literal is still read.
            "// cfg(miri) in a comment\n#[cfg(miri)]",
            "/* a /* nested */ block */ #[cfg(miri)]",
            "let s = \"a \\\" quote\"; #[cfg(miri)]",
            "let s = r#\"raw \"# ; #[cfg(miri)]",
            "let c = '\"'; let d = '\\''; #[cfg(miri)]",
            "fn f<'a>(x: &'a str) {} #[cfg(miri)]",
            "let r = rx; #[cfg(miri)]",
        ] {
            assert!(uses_miri_cfg(gated), "{gated}");
        }
        for mention in [
            "// just miri skips this (slow)\nfn miri_like() {}",
            "// skipped under cfg(miri)\nfn f() {}",
            "/// Doc: `#[cfg_attr(miri, ignore)]` would hide it.\nfn f() {}",
            "//! Module doc: not(miri)\n",
            "/* cfg(miri) /* nested cfg(miri) */ still a comment cfg(miri) */",
            "let s = \"cfg(miri)\";",
            "let s = \"escaped \\\" then cfg(miri)\";",
            "let s = r#\"raw \" cfg(miri) \"#;",
            "let s = br\"cfg(miri)\";",
            "let s = br#\"a \" cfg(miri) \"#;",
            "let c = '\"'; let s = \"cfg(miri)\";",
            "fn f<'a>(x: &'a str) -> &'a str { \"cfg(miri)\" }",
        ] {
            assert!(!uses_miri_cfg(mention), "{mention}");
        }
        let targets = names(&["-p", "a", "--lib", "--package", "b", "--test", "p"]);
        assert_eq!(packages(&targets), ["a", "b"]);
    }

    /// The recipe as committed: if a line stopped parsing, its filters would go unchecked.
    /// ROADMAP 0.6.13: the functions that need the file system, found in source.
    #[test]
    fn finds_tests_that_need_the_file_system() {
        let source = r#"
            mod tests {
                proptest::proptest! {
                    #![proptest_config(proptest::test_runner::Config { cases: 8, ..Default::default() })]
                    #[test]
                    fn a_prop(x in 0u8..4) { assert!(x < 4); }
                    /// Also one.
                    #[test]
                    fn b_prop(y in 0u8..4) { let _ = y; }
                }
                proptest! {
                    #![proptest_config(Config { failure_persistence: None, ..Config::default() })]
                    #[test]
                    fn quiet_prop(x in 0u8..4) { let _ = x; }
                }
                #[test]
                fn runner() { let mut r = TestRunner::new(Config::default()); r.run(&any::<u8>(), |_| Ok(())).unwrap(); }
                #[test]
                fn quiet_runner() {
                    let mut r = TestRunner::new(Config { failure_persistence: None, ..Config::default() });
                    let _ = r;
                }
                #[test]
                fn reads_a_fixture() { let b = std::fs::read("x").unwrap(); let _ = b; }
                #[test]
                fn in_a_temp_dir() { let d = tempfile::tempdir().unwrap(); let _ = d; }
                #[test]
                fn pure() { assert_eq!(1 + 1, 2); }
                // proptest! { fn commented_out() {} } and "std::fs::read" in a string are not code.
                #[test]
                fn mentions_in_literals() { let s = "std::fs::read proptest! TestRunner::new("; let _ = s; }
            }
        "#;
        let found: Vec<(String, &str)> = fs_tests(source, "a::b")
            .into_iter()
            .map(|f| {
                assert_eq!(f.module, "a::b");
                let kind = if f.reason.contains("proptest!") {
                    "prop"
                } else if f.reason.contains("TestRunner") {
                    "runner"
                } else {
                    "fs"
                };
                (f.name, kind)
            })
            .collect();
        assert_eq!(
            found,
            [
                ("a_prop".to_owned(), "prop"),
                ("b_prop".to_owned(), "prop"),
                ("runner".to_owned(), "runner"),
                ("reads_a_fixture".to_owned(), "fs"),
                ("in_a_temp_dir".to_owned(), "fs"),
            ]
        );
    }

    #[test]
    fn module_paths_follow_the_files() {
        let src = Path::new("/c/src");
        assert_eq!(module_of(src, Path::new("/c/src/lib.rs")), "");
        assert_eq!(
            module_of(src, Path::new("/c/src/segment/read/fst_check.rs")),
            "segment::read::fst_check"
        );
        assert_eq!(module_of(src, Path::new("/c/src/db/mod.rs")), "db");
        let t = Path::new("/c/tests/wal.rs");
        assert_eq!(module_of(t, t), "");
        assert_eq!(
            module_of(
                Path::new("/c/tests/segment"),
                Path::new("/c/tests/segment/ranged.rs")
            ),
            "ranged"
        );
    }

    #[test]
    fn a_test_that_needs_the_file_system_must_be_skipped() {
        let tests = names(&[
            "a::b::tests::a_prop",
            "a::b::tests::pure",
            "a::c::tests::a_prop",
            "x::y",
        ]);
        let fs = vec![FsTest {
            module: "a::b".into(),
            name: "a_prop".into(),
            reason: "is a `proptest!` test, whose failure persistence calls `getcwd`",
        }];
        // Selected and not skipped: reported, by its full name, with the skip to add.
        let problems = fs_problems(&run(&["a::b"], &[]), &tests, &fs);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("`a::b::tests::a_prop`") && problems[0].contains("--skip a_prop")
        );
        // Skipped, or not selected: nothing. A same-named test in another module is not that function.
        assert_eq!(
            fs_problems(&run(&["a::b"], &["a_prop"]), &tests, &fs),
            Vec::<String>::new()
        );
        assert_eq!(
            fs_problems(&run(&["x::"], &[]), &tests, &fs),
            Vec::<String>::new()
        );
        assert_eq!(
            fs_problems(&run(&["a::c"], &[]), &tests, &fs),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_repository_recipe_parses() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let runs = parse_recipe(&std::fs::read_to_string(root.join("justfile")).unwrap()).unwrap();
        let targets: Vec<String> = runs.iter().map(|r| r.targets.join(" ")).collect();
        assert_eq!(
            targets,
            [
                "-p persia-format --lib",
                "-p persia-format --doc",
                "-p persia-engine --lib",
                "-p persia-engine --test manifest --test wal --test document_encoding",
                "-p persia-blob --lib",
                "-p persia-blob --doc",
            ]
        );
        assert!(runs[2].filters.contains(&"document::".to_owned()) && runs[2].skips.len() > 1);
        assert!(runs[3].filters.is_empty() && runs[3].skips.len() > 1);
    }
}
