//! `docs/stability.md`, what a version number promises (ROADMAP 10.5.8).
//!
//! - **The page and its surfaces.** `docs/stability.md` has a `## ` section for each surface a version number speaks
//!   for ([`SURFACES`]: the Rust API, the server's HTTP API, the on-disk format), and links SPEC §15, where the
//!   format's own version is defined.
//! - **Linked from README and `CONTRIBUTING.md`.** Each links the page, so a user and a contributor find it.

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
    assert!(links_the_page("[stability](docs/stability.md#the-rust-api)"));
    assert!(!links_the_page("see docs/stability.md"));
    assert!(!links_the_page("[x](./docs/stability.mdx)"));
}
