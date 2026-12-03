//! What a published crate's tests need at run time ships with its package (ROADMAP 10.1.55; SPEC §15; ADR-0063,
//! 2026-11-28 amendment). The include check (`includes.rs`) reads compile-time includes; these three read the rest.
//!
//! - **No run-time read outside the crate.** `cargo test` runs a crate's tests with the crate directory as the working
//!   directory, and `env!("CARGO_MANIFEST_DIR")` is that directory, so a test reaches outside it only through a path
//!   that climbs: a `..` component in a literal of the statement that names `CARGO_MANIFEST_DIR` or `current_dir(`
//!   (`.join("../x")`, `concat!(env!(..), "/../x")`, `format!("{}/../x", env!(..))`,
//!   `current_dir()?.join("../x")`), a `.parent(` or `.ancestors(` call in such a statement
//!   (`Path::new(env!(..)).parent()`, `std::env::current_dir()?.ancestors()`), or a literal starting with `../`
//!   handed to `Path::new`, `PathBuf::from`, `File::open`, `File::create` or any `fs::` call. All three are refused
//!   in every source file of a published crate ([`published_crates`]). A `../` or a `.parent(` elsewhere (a message,
//!   a comment, a statement that starts from another path) is not a read. The rule is per statement and conservative
//!   within it: a `.parent(` on a descendant of the root in the same statement
//!   (`Path::new(env!(..)).join("tests/x").parent()`) is refused too; put it in a statement of its own.
//! - **No dev-dependency that is never published.** `cargo package` strips path-only dev-dependencies, so a test that
//!   needs one does not build from the package. A published crate's `[dev-dependencies]` may name no workspace member
//!   whose own manifest writes `publish = false` (`x.workspace = true` is resolved through the root
//!   `[workspace.dependencies]`, a `path = ".."` entry against the crate's directory).
//! - **Fixture copies equal their owner's file.** A golden family lives in the crate whose tests own it
//!   ([`FAMILY_OWNERS`], SPEC §15); a copy under another member's `tests/fixtures/<family>/` must be byte for byte the
//!   owner's file, and no family lives at the repository root. The fuzz seed copies have their own check
//!   (`includes.rs`).

use std::path::{Path, PathBuf};

use super::guides::{read, root};
use super::includes::{
    files_under, meant_to_publish, members, normalize, published_crates, rust_files,
};

/// The crate that owns each golden family (SPEC §15). A family not listed (`stem`, `fuzz_seeds`) is a crate's own.
const FAMILY_OWNERS: &[(&str, &str)] = &[
    ("format", "crates/persia-format"),
    ("manifest", "crates/persia-engine"),
    ("tombstones", "crates/persia-engine"),
    ("wal", "crates/persia-engine"),
    ("segment", "crates/persia-engine"),
    ("database", "crates/persia-engine"),
    ("blob-manifest", "crates/persia-blob"),
    ("blob-pack", "crates/persia-blob"),
    ("blob-lease", "crates/persia-blob"),
    ("local", "crates/persia-storage"),
];

/// The calls whose string argument is a path of the working directory.
const PATH_CALLS: &[&str] = &["Path::new", "PathBuf::from", "File::open", "File::create"];

/// The plain string literals of `text` (`"..."`, `\"` escaped; a raw string is not read), as (offset of the opening
/// quote, contents). A char literal `'"'` is skipped.
fn literals(text: &str) -> Vec<(usize, &str)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"'\"'") {
            i += 3;
            continue;
        }
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < bytes.len() && bytes[i] != b'"' {
            i += if bytes[i] == b'\\' { 2 } else { 1 };
        }
        if i >= bytes.len() {
            break;
        }
        if let Some(inner) = text.get(start + 1..i) {
            found.push((start, inner));
        }
        i += 1;
    }
    found
}

/// Whether a path literal has a `..` component (either separator).
fn climbs(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| part == "..")
}

/// Whether a line ends a statement or an item: `;`, `{`, `}` or nothing.
fn ends_statement(line: &str) -> bool {
    let line = line.trim_end();
    line.is_empty() || line.ends_with([';', '{', '}'])
}

/// The byte spans `(start, end)` of each line of `text`, without its `\n` (ASCII, so every span is on char
/// boundaries).
fn line_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = 0;
    for (newline, _) in text.match_indices('\n') {
        spans.push((start, newline));
        start = newline + 1;
    }
    spans.push((start, text.len()));
    spans
}

/// The lines of the statement around offset `at`: the line holding it, the lines before it back to one that ends a
/// statement, and the lines after it up to the first that ends one (that line included).
fn statement_around(text: &str, at: usize) -> &str {
    let spans = line_spans(text);
    let line = |i: usize| text.get(spans[i].0..spans[i].1).unwrap_or_default();
    let current = spans
        .iter()
        .position(|&(start, end)| start <= at && at <= end)
        .unwrap_or(0);
    let mut first = current;
    while first > 0 && !ends_statement(line(first - 1)) {
        first -= 1;
    }
    let mut last = current;
    while last + 1 < spans.len() && !ends_statement(line(last)) {
        last += 1;
    }
    text.get(spans[first].0..spans[last].1).unwrap_or_default()
}

/// The callee when `before` (the text up to a string literal) ends with `<callee>(` and the callee is one of
/// [`PATH_CALLS`] (also qualified, `std::path::Path::new`) or a `fs::` function, except `symlink`, `symlink_file`
/// and `symlink_dir`: their first argument is the link's content, which the OS resolves against the link's
/// directory, not a path of the working directory.
fn path_call(before: &str) -> Option<&str> {
    let before = before.trim_end().strip_suffix('(')?.trim_end();
    let start = before
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
        .map_or(0, |i| i + 1);
    let callee = before.get(start..).unwrap_or_default();
    let function = callee.rsplit("::").next().unwrap_or_default();
    if function.starts_with("symlink") {
        return None;
    }
    let named = PATH_CALLS
        .iter()
        .any(|call| callee == *call || callee.ends_with(&format!("::{call}")));
    (named || callee.contains("fs::")).then_some(callee)
}

/// Whether offset `at` is in a `//` comment: its line, up to `at` and with the contents of string literals dropped
/// (`"file://x"` is a string), holds `//`.
fn in_line_comment(text: &str, at: usize) -> bool {
    let line_start = text
        .get(..at)
        .and_then(|head| head.rfind('\n'))
        .map_or(0, |i| i + 1);
    let prefix = text.get(line_start..at).unwrap_or_default();
    let (mut in_string, mut escaped, mut previous_slash) = (false, false, false);
    for c in prefix.chars() {
        if in_string {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => in_string = false,
                _ => escaped = false,
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '/' if previous_slash => return true,
            _ => {}
        }
        previous_slash = c == '/';
    }
    false
}

/// The calls that climb a path: each goes to an ancestor of its receiver, so on the crate directory or the working
/// directory (where `cargo test` runs a crate's tests) each leaves the crate without a `..` literal.
const CLIMB_CALLS: &[&str] = &[".parent(", ".ancestors("];

/// The code of `text`: the contents of its string literals dropped (the quotes stay) and its `//` comments cut, so a
/// `.parent(` in a message or a comment is not read as a call. Once the literals are empty, every `//` left is a
/// comment (`"file://x"` is gone).
fn code_of(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (start, inner) in literals(text) {
        // Up to and including the opening quote; `from` lands on the closing one.
        out.push_str(text.get(from..=start).unwrap_or_default());
        from = start + 1 + inner.len();
    }
    out.push_str(text.get(from..).unwrap_or_default());
    out.lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether offset `at` is inside a string literal of `text` (its quotes excluded).
fn in_literal(text: &str, at: usize) -> bool {
    literals(text)
        .iter()
        .any(|&(start, inner)| start < at && at < start + 1 + inner.len())
}

/// The run-time reads outside the crate in `text`, the source of `file`, as `file:line: ...` messages (the module
/// doc's three forms). A `CARGO_MANIFEST_DIR` or `current_dir()` hit is reported at the line that names it; a `//`
/// comment is no read, and `current_dir(` inside a string or after a `.` (`Command::current_dir`, a setter) is not
/// `std::env`'s.
pub(super) fn runtime_reads_outside(file: &Path, text: &str) -> Vec<String> {
    let line_of = |at: usize| text.get(..at).map_or(0, |head| head.matches('\n').count()) + 1;
    let mut found = Vec::new();
    for (at, _) in text.match_indices("CARGO_MANIFEST_DIR") {
        if in_line_comment(text, at) {
            continue;
        }
        let statement = statement_around(text, at);
        found.extend(climbs_from(
            file,
            line_of(at),
            "CARGO_MANIFEST_DIR",
            statement,
        ));
    }
    for (at, _) in text.match_indices("current_dir(") {
        let after_dot = text.get(..at).is_some_and(|head| head.ends_with('.'));
        if after_dot || in_line_comment(text, at) || in_literal(text, at) {
            continue;
        }
        let statement = statement_around(text, at);
        found.extend(climbs_from(file, line_of(at), "current_dir()", statement));
    }
    for (at, literal) in literals(text) {
        if !(literal.starts_with("../") || literal.starts_with("..\\") || literal == "..")
            || in_line_comment(text, at)
        {
            continue;
        }
        if let Some(callee) = path_call(text.get(..at).unwrap_or_default()) {
            found.push(format!(
                "{}:{}: `{callee}(\"{literal}\")` names a path outside the crate directory, where `cargo test` runs \
                 the tests",
                file.display(),
                line_of(at)
            ));
        }
    }
    found
}

/// The messages for every climb in `statement`, a statement at `line` of `file` that starts from `root`
/// (`CARGO_MANIFEST_DIR` or `current_dir()`), the crate directory: each string literal with a `..` component
/// ([`climbs`]), then each of [`CLIMB_CALLS`] in the statement's code (its string literals dropped). The two roots
/// are the same directory under `cargo test`, so both forms are refused on either.
fn climbs_from(file: &Path, line: usize, root: &str, statement: &str) -> Vec<String> {
    let mut found: Vec<String> = literals(statement)
        .into_iter()
        .filter(|(_, literal)| climbs(literal))
        .map(|(_, literal)| {
            format!(
                "{}:{line}: `{root}` with \"{literal}\", a path that climbs out of the crate directory, which \
                 `cargo package` does not ship",
                file.display()
            )
        })
        .collect();
    let code = code_of(statement);
    found.extend(
        CLIMB_CALLS
            .iter()
            .filter(|call| code.contains(*call))
            .map(|call| {
                format!(
                    "{}:{line}: `{root}` with `{call}`, a call that climbs out of the crate directory, which \
                     `cargo package` does not ship",
                    file.display()
                )
            }),
    );
    found
}

/// The directory (relative to the root) of the workspace member a dependency entry names: `path` of the entry
/// itself (against `crate_dir`), or of the root `[workspace.dependencies]` entry it inherits with
/// `workspace = true`. `None` for a registry crate.
fn member_of(
    crate_dir: &Path,
    name: &str,
    entry: &toml::Value,
    workspace_deps: &toml::Table,
) -> Option<PathBuf> {
    let table = entry.as_table()?;
    if table.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
        let inherited = workspace_deps.get(name)?.as_table()?;
        return normalize(Path::new(inherited.get("path")?.as_str()?));
    }
    normalize(&crate_dir.join(table.get("path")?.as_str()?))
}

/// The `[dev-dependencies]` of `manifest` (the manifest at `crate_dir`) that are workspace members `publishes` says
/// are never published (`None`: not a member), as messages.
pub(super) fn unpublished_dev_dependencies(
    crate_dir: &Path,
    manifest: &toml::Table,
    workspace_deps: &toml::Table,
    publishes: &dyn Fn(&Path) -> Option<bool>,
) -> Vec<String> {
    let Some(deps) = manifest
        .get("dev-dependencies")
        .and_then(toml::Value::as_table)
    else {
        return Vec::new();
    };
    deps.iter()
        .filter_map(|(name, entry)| {
            let member = member_of(crate_dir, name, entry, workspace_deps)?;
            (publishes(&member) == Some(false)).then(|| {
                format!(
                    "{}: dev-dependency `{name}` is {}, which is never published, so `cargo package` strips it and \
                     the tests that use it do not build from the package",
                    crate_dir.display(),
                    member.display()
                )
            })
        })
        .collect()
}

/// `publish` of the member at `dir` (relative to the root), read from its manifest; `None` when there is none.
fn publishes(dir: &Path) -> Option<bool> {
    let manifest = root().join(dir).join("Cargo.toml");
    let text = std::fs::read_to_string(manifest).ok()?;
    let table: toml::Table = text.parse().ok()?;
    Some(meant_to_publish(table.get("package")?.as_table()?))
}

fn manifest_of(dir: &Path) -> toml::Table {
    read(dir.join("Cargo.toml").to_str().unwrap())
        .parse()
        .unwrap()
}

/// No published crate's test reads a file outside the crate directory at run time (ROADMAP 10.1.55).
#[test]
fn published_crates_read_nothing_outside_their_directory_at_run_time() {
    let crates = published_crates();
    let mut found = Vec::new();
    for crate_dir in &crates {
        for file in rust_files(crate_dir) {
            found.extend(runtime_reads_outside(&file, &read(file.to_str().unwrap())));
        }
    }
    assert!(found.is_empty(), "{found:#?}");
    // Not vacuous: the never-published tooling reads the repository from its directory, which the rule refuses; it
    // is left out by its manifest's `publish = false`, not by the classifier.
    assert!(!crates.contains(&PathBuf::from("xtask")));
    let xtask: Vec<String> = rust_files(Path::new("xtask"))
        .iter()
        .flat_map(|f| runtime_reads_outside(f, &read(f.to_str().unwrap())))
        .collect();
    assert!(!xtask.is_empty(), "xtask reads the repository root");
}

#[test]
fn each_refused_spelling_of_a_climbing_read_is_classified() {
    let file = Path::new("crates/x/tests/t.rs");
    let check = |text: &str| runtime_reads_outside(file, text);
    // Refused: each spelling of a read that leaves the crate directory.
    for text in [
        r#"let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wal/v1");"#,
        "fn dir() -> PathBuf {\n    PathBuf::from(env!(\"CARGO_MANIFEST_DIR\"))\n        .join(\"../../tests/fixtures/x\")\n}",
        r#"let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/x/");"#,
        "let dir = concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    \"/../../tests/fixtures/x/\"\n);",
        r#"let dir = format!("{}/../../tests/fixtures/x", env!("CARGO_MANIFEST_DIR"));"#,
        r#"let p = Path::new("../../tests/fixtures/x");"#,
        r#"let p = std::path::PathBuf::from("../x");"#,
        r#"let bytes = std::fs::read("../../tests/fixtures/x").unwrap();"#,
        r#"let text = fs::read_to_string("../x").unwrap();"#,
        r#"let f = File::open("../x").unwrap();"#,
        r#"let f = std::fs::File::create( "../x" ).unwrap();"#,
        r#"let p = Path::new("..");"#,
        // Climbing without a `..` literal: an ancestor of the crate directory or of the working directory.
        r#"let dir = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().join("tests/fixtures/x");"#,
        "fn dir() -> PathBuf {\n    Path::new(env!(\"CARGO_MANIFEST_DIR\"))\n        .parent()\n        .unwrap()\n        .join(\"tests/fixtures/x\")\n}",
        r#"let dir = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().join("x");"#,
        r#"let dir = std::env::current_dir()?.parent().unwrap().join("tests/fixtures/x");"#,
        r"let dir = env::current_dir().unwrap().ancestors().nth(2).unwrap().to_path_buf();",
        "let dir = current_dir()\n    .unwrap()\n    .parent()\n    .unwrap()\n    .to_path_buf();",
        // A `..` literal on the working directory, as on `CARGO_MANIFEST_DIR`.
        r#"let dir = std::env::current_dir().unwrap().join("../../tests/fixtures/x");"#,
        "let dir = env::current_dir()\n    .unwrap()\n    .join(\"../x\");",
    ] {
        let found = check(text);
        assert_eq!(found.len(), 1, "{text}: {found:?}");
        assert!(found[0].starts_with("crates/x/tests/t.rs:"), "{found:?}");
    }
    // Passing: a path inside the crate, `..` in a string that is not a read, a tempdir, a message, a comment.
    for text in [
        r#"let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wal/v1");"#,
        r#"let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fuzz_seeds/frame/");"#,
        "fn dir() -> PathBuf {\n    PathBuf::from(env!(\"CARGO_MANIFEST_DIR\")).join(\"tests/fixtures/x\")\n}\n\nfn other() {\n    let s = \"../not/a/read\";\n}",
        r#"assert!(ok, "a path such as ../x is refused");"#,
        r#"let s = "../"; // not handed to a path call"#,
        r#"let p = dir.path().join("../sibling");"#,
        r#"let p = Path::new("sub/../x");"#,
        "// `Path::new(\"../x\")` would leave the crate\nlet x = 1;",
        r#"let dir = Path::new(env!("CARGO_MANIFEST_DIR")); let other = "...";"#,
        // A comment is not a read, also one that names the manifest directory.
        "// `Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../x\")` would be refused\nlet x = 1;",
        // A symlink's content is resolved against the link's directory, not read from the working directory.
        r#"std::os::unix::fs::symlink("../real/app.persia", &link).unwrap();"#,
        // A `.parent(` in the next statement, on another path, in a message, or in a comment is not a climb; the
        // `Command::current_dir` setter is not `std::env::current_dir`.
        "let p = Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"tests/x\");\nlet parent = p.parent().unwrap();",
        r"let parent = dir.path().parent().unwrap();",
        r#"let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/x"); assert!(ok, ".parent( is refused");"#,
        r"let here = std::env::current_dir().unwrap(); // not its .parent( or .ancestors(",
        r"let out = Command::new(bin).current_dir(dir.path().parent().unwrap()).output().unwrap();",
        r#"let s = "std::env::current_dir().parent()";"#,
    ] {
        let found = check(text);
        assert!(found.is_empty(), "{text}: {found:?}");
    }
    // The line number is the read's.
    let found = check("\n\nlet p = Path::new(\"../x\");");
    assert!(found[0].starts_with("crates/x/tests/t.rs:3: "), "{found:?}");
}

#[test]
fn statements_are_cut_at_their_ends() {
    let text = "fn a() -> PathBuf {\n    PathBuf::from(env!(\"CARGO_MANIFEST_DIR\"))\n        .join(\"x\")\n}\n\nfn b() {\n    let s = \"../y\";\n}\n";
    let at = text.find("CARGO_MANIFEST_DIR").unwrap();
    assert_eq!(
        statement_around(text, at),
        "    PathBuf::from(env!(\"CARGO_MANIFEST_DIR\"))\n        .join(\"x\")\n}"
    );
    let text = "let a = 1;\nlet d = concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    \"/x\"\n);\nlet s = \"../z\";";
    let at = text.find("CARGO_MANIFEST_DIR").unwrap();
    assert_eq!(
        statement_around(text, at),
        "let d = concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    \"/x\"\n);"
    );
    assert_eq!(
        literals(r#"a("x", '"', "y\"z")"#),
        vec![(2, "x"), (12, "y\\\"z")]
    );
}

/// No published crate has a dev-dependency on a workspace member that is never published (ROADMAP 10.1.55).
#[test]
fn no_published_crate_has_a_dev_dependency_that_is_never_published() {
    let workspace: toml::Table = read("Cargo.toml").parse().unwrap();
    let workspace_deps = workspace["workspace"]["dependencies"].as_table().unwrap();
    let mut found = Vec::new();
    for crate_dir in published_crates() {
        found.extend(unpublished_dev_dependencies(
            &crate_dir,
            &manifest_of(&crate_dir),
            workspace_deps,
            &publishes,
        ));
    }
    assert!(found.is_empty(), "{found:#?}");
    // Not vacuous, on the real manifests: the never-published engine tests do depend on `persia-testutil`.
    let engine_tests = Path::new("crates/persia-engine-tests");
    let found = unpublished_dev_dependencies(
        engine_tests,
        &manifest_of(engine_tests),
        workspace_deps,
        &publishes,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("`persia-testutil` is crates/persia-testutil"),
        "{found:?}"
    );
}

#[test]
fn a_workspace_inherited_dev_dependency_is_resolved_to_its_member() {
    let workspace_deps: toml::Table =
        "gen = { path = \"crates/gen\" }\nlib = { path = \"crates/lib\" }\nserde = \"1\"\n"
            .parse()
            .unwrap();
    let publishes = |dir: &Path| match dir.to_str().unwrap() {
        "crates/gen" | "crates/local-gen" => Some(false),
        "crates/lib" => Some(true),
        _ => None,
    };
    let check = |manifest: &str| {
        let manifest: toml::Table = manifest.parse().unwrap();
        unpublished_dev_dependencies(
            Path::new("crates/x"),
            &manifest,
            &workspace_deps,
            &publishes,
        )
    };
    // Refused: inherited from the workspace, and a direct path, both to a member that is `publish = false`.
    let found = check("[dev-dependencies]\ngen.workspace = true\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("crates/x: dev-dependency `gen` is crates/gen,"),
        "{found:?}"
    );
    let found = check("[dev-dependencies]\ngen = { path = \"../local-gen\" }\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("crates/local-gen"), "{found:?}");
    // Passing: a published member, a registry crate, a normal dependency on the unpublished one (not this check's), none.
    for manifest in [
        "[dev-dependencies]\nlib.workspace = true\n",
        "[dev-dependencies]\nserde.workspace = true\nproptest = \"1\"\n",
        "[dependencies]\ngen.workspace = true\n",
        "[package]\nname = \"x\"\n",
    ] {
        assert!(check(manifest).is_empty(), "{manifest}");
    }
}

/// Every copy of a golden file under another member's `tests/fixtures/<family>/` equals the owner's file, and no
/// family lives at the repository root (SPEC §15, ROADMAP 10.1.55).
#[test]
fn fixture_copies_equal_their_owners_file() {
    let at_root = Path::new("tests/fixtures");
    if root().join(at_root).is_dir() {
        let left = files_under(at_root, |_| true);
        assert!(
            left.is_empty(),
            "golden files live in their owning crate: {left:?}"
        );
    }
    for (family, owner) in FAMILY_OWNERS {
        assert!(
            root()
                .join(owner)
                .join("tests/fixtures")
                .join(family)
                .is_dir(),
            "{owner} owns the family {family} and must hold it"
        );
    }
    let mut copies = 0;
    let mut differ = Vec::new();
    for member in members() {
        let fixtures = member.join("tests/fixtures");
        if !root().join(&fixtures).is_dir() {
            continue;
        }
        for (family, owner) in FAMILY_OWNERS {
            if Path::new(owner) == member || !root().join(&fixtures).join(family).is_dir() {
                continue;
            }
            for copy in files_under(&fixtures.join(family), |_| true) {
                let source = Path::new(owner).join(copy.strip_prefix(&member).unwrap());
                copies += 1;
                match std::fs::read(root().join(&source)) {
                    Ok(bytes) if bytes == std::fs::read(root().join(&copy)).unwrap() => {}
                    Ok(_) => differ.push(format!(
                        "{} differs from {}",
                        copy.display(),
                        source.display()
                    )),
                    Err(e) => differ.push(format!(
                        "{} copies {}, which is not there: {e}",
                        copy.display(),
                        source.display()
                    )),
                }
            }
        }
    }
    // persia-storage's six `format/v1.0` files and persia-cli's four `segment/v1.0` files: the check is not vacuous.
    assert!(copies >= 10, "{copies} copies found");
    assert!(differ.is_empty(), "{differ:#?}");
}
