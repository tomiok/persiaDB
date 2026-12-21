//! The website guides (ROADMAP 10.1.34, 10.1.43). The include paths of the published crates are `includes.rs`.
//!
//! **Guide samples are doctests of the public API.** `crates/persia-docs/src/guides.rs` runs the guides' Rust
//! samples as doctests (its module docs say with which features, and what the compiler cannot refuse there); this
//! check keeps it wired, keeps every page it lists present with a Rust sample, and refuses names a guide has
//! reached for outside the documented API. Pages are the `#[doc = include_str!("...")]` lines of `guides.rs`
//! outside comments ([`pages`]). A block is a sample when rustdoc collects it as a doctest ([`doctest`], from
//! `crate::fences`, which the doctest coverage check of `cargo xtask public-api` shares): a port of rustdoc 1.100's
//! info-string tokenizer and its Rust rule, unit-tested here against what that rustdoc did with each string, so
//! `no_run`, `ignore`, `should_panic`, `compile_fail`, `edition20xx` or `{.class}` blocks are samples too, and an
//! Expressive Code `rust title="..."` is not (rustdoc's tokenizer stops at the `=` and runs nothing). A toolchain
//! bump re-checks that table: put each string of `fences_are_rust_as_rustdoc_reads_them` over a block and compare
//! `rustdoc --test --test-args --list`. Indented code blocks (which rustdoc also runs) are not read as samples; the
//! guides use fences only.

use std::path::{Path, PathBuf};

pub(super) use crate::fences::{Fence, doctest, fences};

pub(super) fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

pub(super) fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

// --- Guide samples (ROADMAP 10.1.34, 10.1.43) ---

/// The pages `guides.rs` runs: the path of each item doc `#[doc = include_str!("<path>")]`, one per line, outside
/// comments (a commented-out or `///`-quoted include names no page).
pub(super) fn pages(guides_rs: &str) -> Vec<&str> {
    let mut depth = 0usize;
    let mut found = Vec::new();
    for line in guides_rs.lines() {
        let trimmed = line.trim();
        let in_comment = depth > 0;
        // Block comments nest in Rust; a line that opens or closes one holds no include of its own here.
        depth += trimmed.matches("/*").count();
        depth = depth.saturating_sub(trimmed.matches("*/").count());
        if in_comment || trimmed.contains("/*") {
            continue;
        }
        if let Some(path) = trimmed
            .strip_prefix("#[doc = include_str!(\"")
            .and_then(|rest| rest.strip_suffix("\")]"))
        {
            found.push(path);
        }
    }
    found
}

/// The website guides `crates/persia-docs/src/guides.rs` runs as doctests are wired (`mod guides` under
/// `#[cfg(doctest)]` in that crate's `lib.rs`, every listed page present, each with a Rust sample), and their samples
/// do not name what a guide has reached for outside the documented API. `cargo test --workspace` links the doctests
/// to a `persia` with `internal` on (feature unification, see `guides.rs`), and every `#[doc(hidden)]` item
/// (`Filter::from_json`, which takes the engine's `QueryLimits`) compiles in a sample: rustdoc alone does not catch
/// them. A block is a sample when rustdoc reads it as Rust ([`doctest`]), whatever its first word.
#[test]
fn guide_samples_are_doctests_of_the_public_api() {
    let lib = read("crates/persia-docs/src/lib.rs");
    assert!(
        lib.contains("#[cfg(doctest)]\nmod guides;"),
        "crates/persia-docs/src/lib.rs: `#[cfg(doctest)] mod guides;` is missing, so no guide sample runs"
    );
    let guides = read("crates/persia-docs/src/guides.rs");
    let pages = pages(&guides);
    assert!(
        !pages.is_empty(),
        "crates/persia-docs/src/guides.rs: no page"
    );
    for page in pages {
        let text = std::fs::read_to_string(root().join("crates/persia-docs/src").join(page))
            .unwrap_or_else(|e| panic!("guides.rs lists {page}, which cannot be read: {e}"));
        let mut samples = 0;
        for block in fences(&text) {
            if !doctest(block.info).rust {
                continue;
            }
            samples += 1;
            for (n, line) in block.lines {
                for refused in [
                    "persia_engine",
                    "persia::internal",
                    "QueryLimits",
                    "Filter::from_json",
                ] {
                    assert!(
                        !line.contains(refused),
                        "{page}:{n}: a guide sample names `{refused}`, which is not the documented API"
                    );
                }
            }
        }
        assert!(
            samples > 0,
            "{page}: no Rust sample, so guides.rs checks nothing of it"
        );
    }
}

/// Each info string with what rustdoc does with a block under it (`rustdoc --test --test-args --list` over one block
/// per string, in a doc comment as the guides are read): collected as a doctest or not. Measured with rustdoc 1.99
/// (2026-11-27) and again with 1.100.1, the pin (2026-12-20, ROADMAP 10.5.19): the same answer for each of the 67, and
/// the tokenizer and `LangString::parse` did not change between the two.
#[test]
fn fences_are_rust_as_rustdoc_reads_them() {
    let rust = [
        "",
        "rust",
        "no_run",
        "ignore",
        "rust,ignore",
        "ignore-windows",
        "ignore-",
        "should_panic",
        "compile_fail",
        "compile_fail,E0425",
        "edition2021",
        "edition2024",
        "edition2021,rust",
        "test_harness,json",
        "compile_fail,json",
        "standalone_crate,json",
        "test_harness",
        "standalone_crate",
        " rust ",
        "rust,",
        "rust\tno_run",
        "rust2021",
        "no_run,json",
        "rust,json",
        "json,rust",
        "\"rust\"",
        "no_run,\"json\"",
        "rust (a comment)",
        "{.rust}",
        "{class=\"rust\"}",
        "{title=\"a b\" .c}",
        "{\"k\"=v}",
        "rust {title=\"x\"}",
        "no_run {k=v}",
        "rust{.x}",
        // The word before `{` is dropped.
        "json{.x}",
    ];
    let not_rust = [
        "json",
        "text",
        "toml",
        "sh",
        "Rust",
        "rs",
        "wrap",
        "custom",
        "json,no_run",
        "json (x) no_run",
        "json {.x} no_run",
        "E0425,compile_fail",
        "edition2021,json",
        "edition2024,json",
        "\"json\"",
        "\"json\",no_run",
        "{k=\"v\"}x",
        "rust;no_run",
        // Tokenizer errors: Expressive Code's `key=value` outside braces, unclosed parts, a stray character.
        "rust title=\"a b\"",
        "title=\"src/main.rs\"",
        "rust title=\"src/main.rs\"",
        "rust,no_run title=\"x y\"",
        "title=\"x y\" rust",
        "no_run title=\"x\"",
        "rust ins={1-3}",
        "mark=3",
        "frame=\"none\"",
        ".rust",
        "rust {.x",
        "rust (unclosed",
        "{=x}",
    ];
    for info in rust {
        assert!(doctest(info).rust, "{info:?} is Rust to rustdoc");
    }
    for info in not_rust {
        assert!(!doctest(info).rust, "{info:?} is not Rust to rustdoc");
    }
    for (info, runs) in [
        ("", true),
        ("rust", true),
        ("should_panic", true),
        ("edition2024", true),
        ("no_run", false),
        ("rust,ignore", false),
        ("ignore-windows", false),
        ("compile_fail", false),
        ("json", false),
    ] {
        assert_eq!(doctest(info).runs, runs, "{info:?}");
    }
}

#[test]
fn fences_open_and_close_as_commonmark() {
    let page = "text\n```rust\nlet a = 1;\n```\n\n  ~~~~ json\n  ```\n  ~~~\n  ~~~~~\n````no_run\n```\n````\n```\nx\n```  \n";
    let blocks: Vec<(&str, usize, Vec<&str>)> = fences(page)
        .into_iter()
        .map(|b| (b.info, b.at, b.lines.into_iter().map(|(_, l)| l).collect()))
        .collect();
    assert_eq!(
        blocks,
        [
            ("rust", 2, vec!["let a = 1;"]),
            ("json", 6, vec!["  ```", "  ~~~"]),
            ("no_run", 10, vec!["```"]),
            ("", 13, vec!["x"]),
        ]
    );
}

#[test]
fn pages_are_item_docs_outside_comments() {
    let guides = r#"
/// `a.md`, also `#[doc = include_str!("quoted.md")]` in a doc comment.
#[doc = include_str!("../../../website/a.md")]
pub struct A;
// #[doc = include_str!("../../../website/commented.md")]
let x = include_str!("../../../website/not-a-doc.md");
/* #[doc = include_str!("../../../website/block.md")]
   #[doc = include_str!("../../../website/block-2.md")]
   /* nested */
   #[doc = include_str!("../../../website/block-3.md")]
*/
    #[doc = include_str!("../../../website/b.md")]
pub struct B;
"#;
    assert_eq!(
        pages(guides),
        ["../../../website/a.md", "../../../website/b.md"]
    );
}
