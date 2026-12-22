//! The files the published crates are compiled with (ROADMAP 10.1.42, 10.1.53).
//!
//! - **Which crates are published.** Every member of the root workspace (`[workspace] members`, `dir/*` expanded)
//!   whose manifest does not write `publish = false` (or `publish = []`) itself ([`published_crates`]). The
//!   workspace's `publish` is `true` since ROADMAP 10.5.1, so a crate that inherits it (`publish.workspace = true`) is
//!   published, and one that is never published says so in its own manifest: `persia-docs` (it reads the website),
//!   `persia-testutil` (a dev-dependency only), `persia-engine-tests` (it needs `persia-testutil`) and `xtask` (repo
//!   tooling). `fuzz/` is its own workspace, not a member.
//! - **Their includes stay in their directory.** No `include_str!`, `include_bytes!` or `include!` (with any of
//!   `(`, `[`, `{`) and no `#[path = "..."]` module attribute (also with blanks, `#[ path = "..."]`, as a raw
//!   identifier, `#[r#path = "..."]`, and applied by a `cfg_attr`, `#[cfg_attr(unix, path = "...")]`: ROADMAP
//!   10.1.54) in a source file under a published crate's directory names a path outside that directory: `cargo
//!   package` ships the crate's directory only, so its first publish (or a test of the published crate) would fail
//!   on one. A path is resolved against the directory of the
//!   file that names it, as rustc does, and normalized lexically (`.` dropped, `..` pops a component); an argument
//!   that is not a plain string literal (`concat!(env!("OUT_DIR"), ..)`, a raw string) cannot be checked and is
//!   refused too. Checks that read files elsewhere in the repository live in `crates/persia-docs`, never published.
//! - **Copies of fuzz seeds stay equal to the corpus.** A crate's tests that check committed fuzz seeds read copies
//!   under its `tests/fixtures/fuzz_seeds/<target>/<name>`; each must be byte for byte the file
//!   `fuzz/corpus/<target>/<name>`, which stays the source (cargo-fuzz reads that directory). A seed changed or
//!   removed in the corpus fails here until its copy follows.
//! - **Copies of the test helper `chain` stay one helper.** Each `tests/**/chain.rs` of a member is byte for byte
//!   `crates/persia-engine/tests/support/chain.rs`, and `fuzz/fuzz_targets/support/chain.rs` holds the same
//!   function (ROADMAP 10.5.60).

use std::path::{Component, Path, PathBuf};

use super::guides::{read, root};

/// The macros whose argument is a path the compiler reads, relative to the file that names it.
const INCLUDE_MACROS: &[&str] = &["include_str!", "include_bytes!", "include!"];

/// `path` without `.` and with each `..` applied to the component before it; `None` when a `..` climbs above the
/// start of `path` or `path` is absolute (both are outside any directory of the repository the check names).
pub(super) fn normalize(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(part) => out.push(part),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// The offset of the first byte after the blanks (ASCII whitespace, newlines included) at `at` of `text`.
fn skip_blanks(text: &str, at: usize) -> usize {
    let rest = text.get(at..).unwrap_or_default();
    at + (rest.len()
        - rest
            .trim_start_matches(|c: char| c.is_ascii_whitespace())
            .len())
}

/// Whether the word `word` (not the start of a longer identifier) is at `at` of `text`.
fn is_word(text: &str, at: usize, word: &str) -> bool {
    text.get(at..)
        .and_then(|rest| rest.strip_prefix(word))
        .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

/// The offset of the word `path` of each `path` attribute in `text`, which makes rustc read a module's file from the
/// path it names: `#[path = "..."]`, with blanks allowed after `#`, `!` and `[` (`#[ path = "..."]`), and `path`
/// as an attribute a `cfg_attr` applies (`#[cfg_attr(unix, path = "...")]`, also after other attributes and in a
/// nested `cfg_attr`), which rustc reads as `#[path = "..."]` when the predicate holds; either name may be a raw
/// identifier (`#[r#path = "..."]`). A `path` inside the predicate (`cfg_attr(all(a, path), ..)`) is not an attribute:
/// only a word after a comma at the `cfg_attr`'s own depth is.
fn path_attributes(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    for (hash, _) in text.match_indices('#') {
        let mut at = skip_blanks(text, hash + 1);
        if text.get(at..).is_some_and(|rest| rest.starts_with('!')) {
            at = skip_blanks(text, at + 1);
        }
        if !text.get(at..).is_some_and(|rest| rest.starts_with('[')) {
            continue;
        }
        read_attribute(text, skip_blanks(text, at + 1), &mut found);
    }
    found
}

/// The offset of `word` when it, or the raw identifier `r#word` (the same name to rustc: `#[r#path = "..."]` reads a
/// module's file as `#[path]` does), is the word at `at` of `text`.
fn attribute_word(text: &str, at: usize, word: &str) -> Option<usize> {
    let raw = text.get(at..).is_some_and(|rest| rest.starts_with("r#"));
    let at = if raw { at + 2 } else { at };
    is_word(text, at, word).then_some(at)
}

/// The attribute whose name starts at `at` of `text`: a `path` goes into `found` (the offset of its word), and a
/// `cfg_attr`'s own attributes are read by [`cfg_attr_paths`].
fn read_attribute(text: &str, at: usize, found: &mut Vec<usize>) {
    if let Some(path) = attribute_word(text, at, "path") {
        found.push(path);
    } else if let Some(cfg_attr) = attribute_word(text, at, "cfg_attr") {
        cfg_attr_paths(text, cfg_attr + "cfg_attr".len(), found);
    }
}

/// The `path` attributes among those of the `cfg_attr` whose name ends at `from` in `text`, into `found` (see
/// [`path_attributes`]): each attribute follows a comma at depth one of its parentheses (the first comma ends the
/// predicate), outside string literals; a nested `cfg_attr` is read the same way.
fn cfg_attr_paths(text: &str, from: usize, found: &mut Vec<usize>) {
    let open = skip_blanks(text, from);
    let Some(args) = text.get(open..).filter(|rest| rest.starts_with('(')) else {
        return;
    };
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    // Every byte compared is ASCII, so a multi-byte character is never taken for one.
    for (i, b) in args.bytes().enumerate() {
        if in_string {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return;
                }
            }
            b',' if depth == 1 => read_attribute(text, skip_blanks(text, open + i + 1), found),
            _ => {}
        }
    }
}

/// The includes of `text`, the source of `file` (relative to the repository root), whose path is not under
/// `crate_dir` (relative to the root), as `file:line: ...` messages: the include macros, with any of their three
/// delimiters, and the `path` attributes ([`path_attributes`]: `#[path = "..."]`, `#[ path = "..."]`,
/// `#[cfg_attr(.., path = "...")]`), which make rustc read a module's file from that path; an attribute is reported
/// at the line of its word `path`. A path is resolved against the directory of `file` (rustc's rule for a `#[path]`
/// outside an inline module, and for every include). An include whose argument is not a plain string literal, or a
/// macro name not followed by a delimiter, is reported as unchecked.
fn includes_outside(file: &Path, text: &str, crate_dir: &Path) -> Vec<String> {
    const ATTRIBUTE: &str = "#[path";
    let dir = file.parent().unwrap_or(Path::new(""));
    // Each include as (offset, the name it is reported by, the text that starts at the offset).
    let mut hits: Vec<(usize, &str, &str)> = Vec::new();
    for name in INCLUDE_MACROS {
        for (at, _) in text.match_indices(name) {
            // `my_include!(` is another macro.
            let before = text.get(..at).and_then(|head| head.chars().next_back());
            if !before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                hits.push((at, name, name));
            }
        }
    }
    hits.extend(
        path_attributes(text)
            .into_iter()
            .map(|at| (at, ATTRIBUTE, "path")),
    );
    let mut found = Vec::new();
    for (at, name, word) in hits {
        let (head, tail) = text.split_at(at);
        let line = head.matches('\n').count() + 1;
        let where_ = format!("{}:{line}", file.display());
        let rest = tail.strip_prefix(word).unwrap_or_default().trim_start();
        // A macro call takes any of the three delimiters (`include_str!["x"]` reads a file as `(` does); the
        // attribute is `path = "..."`.
        let opened = if name == ATTRIBUTE {
            rest.strip_prefix('=')
        } else {
            rest.strip_prefix('(')
                .or_else(|| rest.strip_prefix('['))
                .or_else(|| rest.strip_prefix('{'))
        };
        let literal = opened
            .map(str::trim_start)
            .and_then(|args| args.strip_prefix('"'))
            .and_then(|args| args.split_once('"'))
            .map(|(path, _)| path)
            .filter(|path| !path.contains('\\'));
        let Some(path) = literal else {
            found.push(format!(
                    "{where_}: `{name}` with an argument that is not a plain string literal, which this check cannot \
                     resolve"
                ));
            continue;
        };
        let inside = normalize(&dir.join(path)).is_some_and(|p| p.starts_with(crate_dir));
        if !inside {
            found.push(format!(
                    "{where_}: `{name}` names \"{path}\", a file outside {}, which `cargo package` does not ship",
                    crate_dir.display()
                ));
        }
    }
    found
}

/// Every file under `dir` (relative to the root) that `keep` accepts, relative to the root, sorted.
pub(super) fn files_under(dir: &Path, keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(root().join(&next)).unwrap() {
            let entry = entry.unwrap();
            let rel = next.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                pending.push(rel);
            } else if keep(&rel) {
                files.push(rel);
            }
        }
    }
    files.sort();
    files
}

/// Every `.rs` file under `dir` (relative to the root), relative to the root.
pub(super) fn rust_files(dir: &Path) -> Vec<PathBuf> {
    files_under(dir, |f| f.extension().is_some_and(|e| e == "rs"))
}

/// Whether a member whose manifest's `[package]` is `package` is meant to be published: unless it writes
/// `publish = false` or `publish = []` itself, as a crate that is never published does. An inherited
/// `publish.workspace = true` is the workspace's `true` (ROADMAP 10.5.1).
pub(super) fn meant_to_publish(package: &toml::Table) -> bool {
    match package.get("publish") {
        Some(toml::Value::Boolean(publish)) => *publish,
        Some(toml::Value::Array(registries)) => !registries.is_empty(),
        _ => true,
    }
}

/// The directories (relative to the root) of every member of the root workspace, from its `members` (a `dir/*`
/// pattern is every subdirectory of `dir` with a `Cargo.toml`; any other glob is refused, as this does not expand
/// it), sorted.
pub(super) fn members() -> Vec<PathBuf> {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let members = manifest["workspace"]["members"].as_array().unwrap();
    let mut dirs = Vec::new();
    for pattern in members.iter().map(|m| m.as_str().unwrap()) {
        if let Some(parent) = pattern.strip_suffix("/*") {
            for entry in std::fs::read_dir(root().join(parent)).unwrap() {
                let dir = Path::new(parent).join(entry.unwrap().file_name());
                if root().join(&dir).join("Cargo.toml").exists() {
                    dirs.push(dir);
                }
            }
        } else {
            assert!(
                !pattern.contains(['*', '?', '[']),
                "member pattern {pattern:?}: expand it here"
            );
            dirs.push(PathBuf::from(pattern));
        }
    }
    dirs.sort();
    dirs
}

/// The members [`meant_to_publish`], read from their manifests.
pub(super) fn published_crates() -> Vec<PathBuf> {
    members()
        .into_iter()
        .filter(|dir| {
            let manifest: toml::Table = read(dir.join("Cargo.toml").to_str().unwrap())
                .parse()
                .unwrap();
            meant_to_publish(manifest["package"].as_table().unwrap())
        })
        .collect()
}

/// No published crate reads a file outside its directory at compile time (ROADMAP 10.1.42, extended to every
/// published crate by 10.1.53).
#[test]
fn published_crates_include_nothing_outside_their_directory() {
    let crates = published_crates();
    // The rule reads the manifests; these say what it must pick today.
    for (dir, published) in [
        ("crates/persia", true),
        ("crates/persia-engine", true),
        ("crates/persia-blob", true),
        ("crates/persia-cli", true),
        ("crates/persia-docs", false),
        ("crates/persia-engine-tests", false),
        ("crates/persia-testutil", false),
        ("xtask", false),
    ] {
        assert_eq!(
            crates.contains(&PathBuf::from(dir)),
            published,
            "{dir} among {crates:?}"
        );
    }
    let mut found = Vec::new();
    for crate_dir in &crates {
        let files = rust_files(crate_dir);
        assert!(
            files.iter().any(|f| f.starts_with(crate_dir.join("src"))),
            "no source under {} among {files:?}",
            crate_dir.display()
        );
        for file in &files {
            let text = read(file.to_str().unwrap());
            found.extend(includes_outside(file, &text, crate_dir));
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn only_a_manifests_own_false_keeps_a_crate_unpublished() {
    for (package, published) in [
        ("publish.workspace = true", true),
        ("", true),
        ("publish = true", true),
        ("publish = [\"registry\"]", true),
        ("publish = false", false),
        ("publish = []", false),
    ] {
        let table: toml::Table = format!("name = \"x\"\n{package}").parse().unwrap();
        assert_eq!(meant_to_publish(&table), published, "{package}");
    }
}

/// Each copy of a fuzz seed under a member's `tests/fixtures/fuzz_seeds/` is the corpus file it copies (ROADMAP
/// 10.1.53).
#[test]
fn fuzz_seed_copies_equal_the_corpus() {
    let mut copies = 0;
    let mut differ = Vec::new();
    for member in members() {
        let seeds = member.join("tests/fixtures/fuzz_seeds");
        if !root().join(&seeds).is_dir() {
            continue;
        }
        for copy in files_under(&seeds, |_| true) {
            let source = Path::new("fuzz/corpus").join(copy.strip_prefix(&seeds).unwrap());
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
    // The seed tests read 32 copies (the engine's 18, persia-format's 14): the check is not vacuous.
    assert!(copies >= 32, "{copies} copies found");
    assert!(differ.is_empty(), "{differ:#?}");
}

/// The helper that prints an error with its causes in test failure messages (ROADMAP 10.5.60) is one file, copied
/// into each crate whose tests use it, since a published crate's tests include nothing outside its directory. Every
/// copy is byte for byte the engine's, whose unit test runs in each crate; the fuzz targets' copy (`test = false`, so
/// a test there could not run) holds the same function.
#[test]
fn chain_helper_copies_are_one_helper() {
    const SOURCE: &str = "crates/persia-engine/tests/support/chain.rs";
    let source = read(SOURCE);
    let mut copies = Vec::new();
    for member in members() {
        let tests = member.join("tests");
        if root().join(&tests).is_dir() {
            copies.extend(files_under(&tests, |f| {
                f.file_name().is_some_and(|n| n == "chain.rs")
            }));
        }
    }
    // persia-engine, persia-storage, persia, persia-blob and persia-cli: the check is not vacuous.
    assert_eq!(copies.len(), 5, "{copies:#?}");
    for copy in &copies {
        assert_eq!(
            read(copy.to_str().unwrap()),
            source,
            "{} differs from {SOURCE}",
            copy.display()
        );
    }
    // From the function's doc comment to its closing brace.
    let function = |text: &str| {
        let (_, from) = text.split_once("/// `error`'s text").unwrap();
        from.split_once("\n}\n").unwrap().0.to_owned()
    };
    let fuzz = read("fuzz/fuzz_targets/support/chain.rs");
    assert_eq!(
        function(&fuzz),
        function(&source),
        "fuzz/fuzz_targets/support/chain.rs"
    );
}

#[test]
fn includes_resolve_against_their_file() {
    let crate_dir = Path::new("crates/persia");
    let check = |file: &str, text: &str| includes_outside(Path::new(file), text, crate_dir);
    // Inside: the same directory, a sibling, out and back in; and another macro.
    for (file, text) in [
        ("crates/persia/src/a.rs", r#"include_str!("b.md")"#),
        (
            "crates/persia/src/a.rs",
            r#"include_bytes!("../tests/data/x.bin")"#,
        ),
        (
            "crates/persia/src/a.rs",
            r#"include_str!("./../../persia/README.md")"#,
        ),
        ("crates/persia/tests/t.rs", "include!( \"common/mod.rs\" )"),
        ("crates/persia/src/a.rs", r#"my_include!("../../../x")"#),
        // A module file, as the tests' shared support modules name theirs.
        (
            "crates/persia/tests/blob.rs",
            "#[path = \"support/store.rs\"]\nmod store;",
        ),
        ("crates/persia/src/a.rs", r#"include_str!["b.md"]"#),
    ] {
        let found = check(file, text);
        assert!(found.is_empty(), "{text}: {found:?}");
    }
    // Outside: the repository, a sibling crate whose name starts with this one's, past the root, absolute.
    for (file, text) in [
        (
            "crates/persia/src/a.rs",
            r#"include_str!("../../../website/x.md")"#,
        ),
        (
            "crates/persia/src/error.rs",
            r#"let doc = include_str!("../../../docs/sdk/c-abi.md");"#,
        ),
        (
            "crates/persia/src/a.rs",
            r#"include_bytes!("../../persia-engine/x")"#,
        ),
        (
            "crates/persia/src/a.rs",
            r#"include!("../../../../../etc/passwd")"#,
        ),
        ("crates/persia/src/a.rs", r#"include_str!("/etc/hosts")"#),
        // The other delimiters, and a module file outside the crate.
        ("crates/persia/src/a.rs", r#"include_str!["../../../x"]"#),
        ("crates/persia/src/a.rs", r#"include_bytes!{"../../../x"}"#),
        (
            "crates/persia/src/a.rs",
            "#[path = \"../../../x.rs\"] mod m;",
        ),
    ] {
        let found = check(file, text);
        assert_eq!(found.len(), 1, "{text}: {found:?}");
        assert!(found[0].starts_with(&format!("{file}:1: ")), "{found:?}");
    }
    // Not a literal: refused, as it cannot be resolved.
    for text in [
        r#"include!(concat!(env!("OUT_DIR"), "/x.rs"))"#,
        r##"include_str!(r#"x.md"#)"##,
        r#"include_str!("a\\b.md")"#,
        // No delimiter, and a `#[path]` without a literal.
        "include_str! <x>",
        "#[path(x)] mod m;",
    ] {
        assert_eq!(check("crates/persia/src/a.rs", text).len(), 1, "{text}");
    }
    // The line number.
    let found = check(
        "crates/persia/src/a.rs",
        "\n\n  include_str!(\"../../../x\")",
    );
    assert!(
        found[0].starts_with("crates/persia/src/a.rs:3: "),
        "{found:?}"
    );
}

/// The `path` attribute in each spelling rustc reads (ROADMAP 10.1.54): blanks after `#`, `!` and `[`, `path` as an
/// attribute of a `cfg_attr`, among others or nested, and raw identifiers; a `path` elsewhere in a `cfg_attr` is no
/// attribute.
#[test]
fn path_attributes_are_read_in_every_spelling() {
    let crate_dir = Path::new("crates/persia");
    let check = |file: &str, text: &str| includes_outside(Path::new(file), text, crate_dir);
    // Outside: one finding each, at the line of the word `path`.
    for (text, line) in [
        ("#[ path = \"../../../x.rs\" ] mod m;", 1),
        ("# [path=\"../../../x.rs\"] mod m;", 1),
        ("#! [ path = \"../../../x.rs\" ]", 1),
        ("#[cfg_attr(unix, path = \"../../../x.rs\")] mod m;", 1),
        (
            "#[cfg_attr(any(unix, windows), allow(dead_code), path = \"../../../x.rs\")] mod m;",
            1,
        ),
        (
            "#[cfg_attr(unix, cfg_attr(test, path = \"../../../x.rs\"))] mod m;",
            1,
        ),
        ("#[\n    path = \"../../../x.rs\"\n]\nmod m;", 2),
        // Raw identifiers, which rustc reads as the same attributes.
        ("#[r#path = \"../../../x.rs\"] mod m;", 1),
        ("#[r#cfg_attr(all(), r#path = \"../../../x.rs\")] mod m;", 1),
        (
            "#[cfg_attr(\n    unix,\n    path = \"../../../x.rs\"\n)]\nmod m;",
            3,
        ),
    ] {
        let found = check("crates/persia/src/a.rs", text);
        assert_eq!(found.len(), 1, "{text}: {found:?}");
        assert!(
            found[0].starts_with(&format!("crates/persia/src/a.rs:{line}: `#[path` names ")),
            "{text}: {found:?}"
        );
    }
    // Not a literal, through a `cfg_attr` too: refused, as it cannot be resolved.
    let found = check(
        "crates/persia/src/a.rs",
        "#[cfg_attr(unix, path = concat!(\"x\"))] mod m;",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("not a plain string literal"), "{found:?}");
    // Inside the crate, or no `path` attribute: a predicate or a string that says `path`, another attribute.
    for (file, text) in [
        (
            "crates/persia/tests/blob.rs",
            "#[cfg_attr(unix, path = \"support/store.rs\")]\nmod store;",
        ),
        (
            "crates/persia/src/a.rs",
            "#[cfg_attr(miri, ignore = \"slow, path = \\\"../../../x\\\" in a string\")] fn f() {}",
        ),
        (
            "crates/persia/src/a.rs",
            "#[cfg_attr(all(unix, path), allow(dead_code))] fn f() {}",
        ),
        ("crates/persia/src/a.rs", "#[pathological] fn f() {}"),
        (
            "crates/persia/src/a.rs",
            "#[cfg_attr(feature = \"x\", doc = \" path = ../../../x\")] fn f() {}",
        ),
    ] {
        let found = check(file, text);
        assert!(found.is_empty(), "{text}: {found:?}");
    }
}
