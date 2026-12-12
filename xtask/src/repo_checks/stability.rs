//! `docs/stability.md`, what a version number promises (ROADMAP 10.5.8).
//!
//! - **The page and its surfaces.** `docs/stability.md` has a `## ` section for each surface a version number speaks
//!   for ([`SURFACES`]: the Rust API, the server's HTTP API, the on-disk format), and links SPEC §15, where the
//!   format's own version is defined.
//! - **Linked from README and `CONTRIBUTING.md`.** Each links the page, so a user and a contributor find it.
//! - **Deprecation (ROADMAP 10.5.9).** The page's `## Deprecation` section states how long a deprecated item stays
//!   and shows a worked example; a `#[deprecated]` in a published crate names `since` (a version) and a note.
//! - **Supported Rust versions (ROADMAP 10.5.10, ADR-0075).** The page states the MSRV, and it is the workspace's
//!   `rust-version`. (That the MSRV is not newer than the pinned toolchain is `repo_checks.rs`' toolchain check.)
//! - **Supported versions (ROADMAP 10.5.11).** The table of release lines in `SECURITY.md` lists the line of the
//!   workspace's version, and the page's `## Supported versions` table is the same table.

use super::guides::read;

/// The page, relative to the repository root.
const PAGE: &str = "docs/stability.md";

/// The `## ` headings the page has, one per surface (ROADMAP 10.5.8).
const SURFACES: [&str; 3] = [
    "The Rust API",
    "The server's HTTP API",
    "The on-disk format",
];

/// The link target of SPEC §15 from `docs/`: GitHub's anchor of `## 15. Versioning and compatibility`.
const SPEC_15: &str = "../SPEC.md#15-versioning-and-compatibility";

/// The `## ` headings of a Markdown text, outside fenced code blocks, in order.
pub(super) fn headings(markdown: &str) -> Vec<&str> {
    let mut fenced = false;
    let mut out = Vec::new();
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced && let Some(heading) = line.strip_prefix("## ") {
            out.push(heading.trim());
        }
    }
    out
}

/// Whether `markdown` has a Markdown link whose target is `target` (an anchor after it allowed).
pub(super) fn links_to(markdown: &str, target: &str) -> bool {
    markdown.match_indices("](").any(|(at, _)| {
        markdown
            .get(at + 2..)
            .and_then(|rest| rest.strip_prefix(target))
            .is_some_and(|after| after.starts_with(')') || after.starts_with('#'))
    })
}

/// What the page lacks: a surface's section or the link to SPEC §15.
fn page_problems(page: &str) -> Vec<String> {
    let have = headings(page);
    let mut problems: Vec<String> = SURFACES
        .iter()
        .filter(|s| !have.contains(s))
        .map(|s| format!("{PAGE}: no `## {s}` section"))
        .collect();
    if !links_to(page, SPEC_15) {
        problems.push(format!("{PAGE}: no link to SPEC §15 ({SPEC_15})"));
    }
    problems
}

/// Whether a file at the repository root links the page (`./docs/stability.md` or `docs/stability.md`).
fn links_the_page(markdown: &str) -> bool {
    links_to(markdown, "./docs/stability.md") || links_to(markdown, "docs/stability.md")
}

#[test]
fn the_stability_page_covers_each_surface_and_links_spec_15() {
    let problems = page_problems(&read(PAGE));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn readme_and_contributing_link_the_stability_page() {
    for file in ["README.md", "CONTRIBUTING.md"] {
        assert!(links_the_page(&read(file)), "{file} does not link {PAGE}");
    }
}

#[test]
fn a_page_without_a_surface_or_the_spec_link_fails() {
    let full = format!(
        "# Stability\n\nSee [SPEC §15]({SPEC_15}).\n\n## The Rust API\n\n## The server's HTTP API\n\n\
         ## The on-disk format\n"
    );
    assert_eq!(page_problems(&full), Vec::<String>::new());
    let no_format = full.replace("## The on-disk format\n", "");
    assert_eq!(page_problems(&no_format).len(), 1, "{no_format}");
    // A heading inside a code block is not a section.
    let fenced = full.replace(
        "## The on-disk format\n",
        "```md\n## The on-disk format\n```\n",
    );
    assert_eq!(page_problems(&fenced).len(), 1, "{fenced}");
    let no_link = full.replace(SPEC_15, "../SPEC.md");
    assert_eq!(page_problems(&no_link).len(), 1, "{no_link}");
}

#[test]
fn a_link_is_a_markdown_link_target() {
    assert!(links_the_page("[stability](./docs/stability.md)"));
    assert!(links_the_page(
        "[stability](docs/stability.md#the-rust-api)"
    ));
    assert!(!links_the_page("see docs/stability.md"));
    assert!(!links_the_page("[x](./docs/stability.mdx)"));
}

// --- Deprecation (ROADMAP 10.5.9) ---

/// The attribute text of every `#[deprecated...]` in `source`, from `#` to its closing `]`: an attribute line is one
/// that starts (after indentation) with `#[deprecated`, as rustfmt writes it, so a doc comment or a string that
/// mentions one is not read. The attribute may span lines; brackets inside string literals are skipped.
fn deprecated_attributes(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let Some(after) = trimmed.strip_prefix("#[deprecated") else {
            continue;
        };
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue; // `#[deprecated_something]`, another attribute
        }
        let mut text = String::new();
        let (mut depth, mut in_string, mut escaped) = (0_i32, false, false);
        'lines: for next in lines.iter().skip(at) {
            let part = if text.is_empty() {
                trimmed
            } else {
                next.trim()
            };
            if !text.is_empty() {
                text.push(' ');
            }
            for c in part.chars() {
                text.push(c);
                if in_string {
                    match (escaped, c) {
                        (true, _) => escaped = false,
                        (false, '\\') => escaped = true,
                        (false, '"') => in_string = false,
                        _ => {}
                    }
                    continue;
                }
                match c {
                    '"' => in_string = true,
                    '[' | '(' => depth += 1,
                    ']' | ')' => {
                        depth -= 1;
                        if depth == 0 {
                            break 'lines;
                        }
                    }
                    _ => {}
                }
            }
        }
        out.push(text);
    }
    out
}

/// What a `#[deprecated...]` attribute lacks: a `since = "X.Y.Z"` and a `note = "..."` that is not empty.
fn deprecated_problems(attribute: &str) -> Vec<&'static str> {
    let args = attribute
        .strip_prefix("#[deprecated(")
        .and_then(|rest| rest.strip_suffix(")]"));
    let Some(args) = args else {
        // `#[deprecated]` or `#[deprecated = "note"]`: no `since`.
        return if attribute.contains('=') {
            vec!["no `since`"]
        } else {
            vec!["no `since`", "no `note`"]
        };
    };
    let pairs = key_string_pairs(args);
    let value = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let mut problems = Vec::new();
    match value("since") {
        None => problems.push("no `since`"),
        Some(since) if !is_release_version(&since) => {
            problems.push("`since` is not a version X.Y.Z");
        }
        Some(_) => {}
    }
    if value("note").is_none_or(|note| note.trim().is_empty()) {
        problems.push("no `note`");
    }
    problems
}

/// The `key = "value"` pairs of an attribute's arguments, in order, the values unescaped as far as `\"` and `\\`
/// (enough to read a note): a comma, a `=` or a bracket inside a value is part of it. Stops at anything else.
fn key_string_pairs(args: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut rest = args.trim_start_matches([' ', ',']);
    while let Some((key, after)) = rest.split_once('=') {
        let key = key.trim();
        let Some(mut chars) = after.trim_start().strip_prefix('"').map(str::chars) else {
            break;
        };
        let mut value = String::new();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => value.extend(chars.next()),
                '"' => {
                    closed = true;
                    break;
                }
                c => value.push(c),
            }
        }
        if !closed || key.is_empty() || !key.chars().all(|c| c.is_alphanumeric() || c == '_') {
            break;
        }
        pairs.push((key.to_owned(), value));
        rest = chars.as_str().trim_start_matches([' ', ',']);
    }
    pairs
}

/// Whether `text` is a release version `X.Y.Z` (no pre-release or build suffix).
pub(super) fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `text` is a release version `X.Y.Z`, with an optional pre-release suffix (`-alpha`, `-rc.1`).
pub(super) fn is_release_version(text: &str) -> bool {
    match text.split_once('-') {
        None => is_version(text),
        Some((core, pre)) => {
            is_version(core)
                && !pre.is_empty()
                && pre
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        }
    }
}

#[test]
fn deprecated_items_of_the_published_crates_name_since_and_a_note() {
    let mut problems = Vec::new();
    for dir in super::includes::published_crates() {
        for file in super::includes::rust_files(&super::guides::root().join(&dir)) {
            let text = std::fs::read_to_string(&file).unwrap();
            for attribute in deprecated_attributes(&text) {
                for problem in deprecated_problems(&attribute) {
                    problems.push(format!("{}: {attribute}: {problem}", file.display()));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "docs/stability.md (Deprecation) asks for `#[deprecated(since = \"X.Y.Z\", note = \"...\")]`:\n{problems:#?}"
    );
}

#[test]
fn a_deprecated_attribute_without_since_or_a_note_fails() {
    let check = |source: &str| -> Vec<Vec<&'static str>> {
        deprecated_attributes(source)
            .iter()
            .map(|a| deprecated_problems(a))
            .collect()
    };
    let none: Vec<&str> = Vec::new();
    let ok = || vec![none.clone()];
    assert_eq!(
        check("#[deprecated(since = \"1.4.0\", note = \"use `limit`\")]\npub fn top() {}"),
        ok()
    );
    // Spread over lines, with brackets and a comma inside the note.
    assert_eq!(
        check(
            "    #[deprecated(\n        since = \"1.4.0\",\n        note = \"use `f(x)[0]`, not this\"\n    )]\n    fn f() {}"
        ),
        ok()
    );
    assert_eq!(
        check("#[deprecated]\nfn f() {}"),
        [vec!["no `since`", "no `note`"]]
    );
    assert_eq!(
        check("#[deprecated = \"use g\"]\nfn f() {}"),
        [vec!["no `since`"]]
    );
    assert_eq!(
        check("#[deprecated(note = \"use g\")]\nfn f() {}"),
        [vec!["no `since`"]]
    );
    assert_eq!(
        check("#[deprecated(since = \"1.4.0\")]\nfn f() {}"),
        [vec!["no `note`"]]
    );
    assert_eq!(
        check("#[deprecated(since = \"1.4.0\", note = \"\")]\nfn f() {}"),
        [vec!["no `note`"]]
    );
    // The first release is a pre-release, so `since` may name one.
    assert_eq!(
        check("#[deprecated(since = \"0.1.0-alpha\", note = \"use g\")]\nfn f() {}"),
        ok()
    );
    assert_eq!(
        check("#[deprecated(since = \"soon\", note = \"use g\")]\nfn f() {}"),
        [vec!["`since` is not a version X.Y.Z"]]
    );
    // A `since` inside the note is the note's text, not the key.
    assert_eq!(
        check("#[deprecated(note = \"a, since = \\\"1.0.0\\\"\")]\nfn f() {}"),
        [vec!["no `since`"]]
    );
    assert_eq!(
        key_string_pairs("since = \"1.4.0\", note = \"use `f(x)[0]`, a = b\""),
        [
            ("since".to_owned(), "1.4.0".to_owned()),
            ("note".to_owned(), "use `f(x)[0]`, a = b".to_owned())
        ]
    );
    // A doc comment or a string that mentions the attribute is not one, nor is another attribute.
    assert_eq!(
        check("/// Use `#[deprecated]` here.\nconst S: &str = \"#[deprecated]\";\n#[deprecated_x]"),
        Vec::<Vec<&str>>::new()
    );
}

/// The body of the `## {heading}` section of a Markdown text: the lines after it up to the next `## ` heading
/// outside a fenced code block.
pub(super) fn section<'a>(markdown: &'a str, heading: &str) -> Option<&'a str> {
    let mut fenced = false;
    let mut start = None;
    let mut offset = 0;
    for line in markdown.split_inclusive('\n') {
        let at = offset;
        offset += line.len();
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            if let Some(start) = start {
                return markdown.get(start..at);
            }
            if h.trim() == heading {
                start = Some(offset);
            }
        }
    }
    start.and_then(|start| markdown.get(start..))
}

#[test]
fn the_deprecation_section_states_the_rule_with_a_worked_example() {
    let page = read(PAGE);
    let body =
        section(&page, "Deprecation").expect("docs/stability.md has no `## Deprecation` section");
    for needed in [
        "at least **one minor release**",
        "only a major release removes it",
        "SPEC §15",
        "**A worked example.**",
        "#[deprecated(since = \"",
    ] {
        assert!(
            body.contains(needed),
            "docs/stability.md, Deprecation: lacks {needed:?}"
        );
    }
}

#[test]
fn a_section_ends_at_the_next_heading_outside_code() {
    let md = "# T\n## A\na\n```\n## not\n```\n## B\nb\n";
    assert_eq!(section(md, "A"), Some("a\n```\n## not\n```\n"));
    assert_eq!(section(md, "B"), Some("b\n"));
    assert_eq!(section(md, "C"), None);
}

// --- Supported Rust versions (ROADMAP 10.5.10, ADR-0075) ---

/// The MSRV `docs/stability.md` states, from its sentence ``The MSRV is **Rust X.Y.Z**``.
fn stated_msrv(page: &str) -> Option<&str> {
    let (_, after) = page.split_once("The MSRV is **Rust ")?;
    let (version, _) = after.split_once("**")?;
    is_version(version).then_some(version)
}

#[test]
fn the_stability_page_states_the_declared_msrv() {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let declared = manifest["workspace"]["package"]["rust-version"]
        .as_str()
        .unwrap();
    let page = read(PAGE);
    let body = section(&page, "Supported Rust versions")
        .expect("docs/stability.md has no `## Supported Rust versions` section");
    assert_eq!(
        stated_msrv(body),
        Some(declared),
        "docs/stability.md states another MSRV than `rust-version` in Cargo.toml (ADR-0075): change both together"
    );
}

#[test]
fn the_stated_msrv_is_read_from_its_sentence() {
    assert_eq!(
        stated_msrv("x The MSRV is **Rust 1.99.0**. y"),
        Some("1.99.0")
    );
    assert_eq!(stated_msrv("The MSRV is **Rust 1.99**."), None);
    assert_eq!(stated_msrv("The MSRV is Rust 1.99.0."), None);
}

// --- Supported versions (ROADMAP 10.5.11) ---

/// The release line of a version: `MAJOR.MINOR.x` (`0.1.0-alpha` is on `0.1.x`), or `None` for text that is not a
/// version `X.Y.Z`, with an optional pre-release or build suffix.
fn release_line(version: &str) -> Option<String> {
    let core = version.split(['-', '+']).next()?;
    is_version(core).then(|| {
        let mut parts = core.split('.');
        let (major, minor) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        format!("{major}.{minor}.x")
    })
}

/// The rows of the first Markdown table in the `## Supported versions` section of `markdown`, each a list of its
/// cells (trimmed), the header and the separator row left out.
fn supported_versions_rows(markdown: &str) -> Option<Vec<Vec<String>>> {
    let body = section(markdown, "Supported versions")?;
    let table: Vec<&str> = body
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .collect();
    let rows = table
        .iter()
        .skip(2)
        .map(|row| {
            row.trim()
                .trim_matches('|')
                .split('|')
                .map(|cell| cell.trim().to_owned())
                .collect()
        })
        .collect();
    Some(rows)
}

/// Whether the table's first column names `line` (as `` `0.1.x` `` or `0.1.x`).
fn table_lists(rows: &[Vec<String>], line: &str) -> bool {
    rows.iter().any(|row| {
        row.first()
            .is_some_and(|cell| cell.trim_matches('`') == line)
    })
}

#[test]
fn security_md_lists_the_release_line_of_the_workspace_version() {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let version = manifest["workspace"]["package"]["version"]
        .as_str()
        .unwrap();
    let line = release_line(version).unwrap_or_else(|| panic!("workspace version {version:?}"));
    let security = read("SECURITY.md");
    let rows = supported_versions_rows(&security)
        .expect("SECURITY.md has no `## Supported versions` section");
    assert!(
        table_lists(&rows, &line),
        "SECURITY.md's supported-versions table lacks `{line}`, the line of the workspace's version {version}: \
         update it and docs/stability.md's (docs/releasing.md)"
    );
    let page = supported_versions_rows(&read(PAGE))
        .expect("docs/stability.md has no `## Supported versions` section");
    assert_eq!(
        page, rows,
        "the supported-versions tables of docs/stability.md and SECURITY.md differ"
    );
}

#[test]
fn a_table_without_the_release_line_fails() {
    assert_eq!(release_line("0.0.0").as_deref(), Some("0.0.x"));
    assert_eq!(release_line("0.1.0-alpha").as_deref(), Some("0.1.x"));
    assert_eq!(release_line("1.12.3+build.5").as_deref(), Some("1.12.x"));
    assert_eq!(release_line("1.2"), None);
    let md = "# S\n\n## Supported versions\n\ntext\n\n| Release line | Bug fixes |\n|---|---|\n\
              | `main` | ✅ |\n| `0.1.x` | ✅ |\n\n## Next\n\n| `0.2.x` | ✅ |\n";
    let rows = supported_versions_rows(md).unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(table_lists(&rows, "0.1.x"));
    // A line after the table, in another section or only in the header is not listed.
    assert!(!table_lists(&rows, "0.2.x"));
    assert!(!table_lists(&rows, "Release line"));
    assert!(supported_versions_rows("# S\n## Other\n| `0.1.x` |\n").is_none());
}
