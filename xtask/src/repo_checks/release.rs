//! Versioning, the changelog and the published crates' manifests (ROADMAP 10.5.1, ADR-0076).
//!
//! - **One version, pinned exactly.** Every internal entry of the root `[workspace.dependencies]` that names a
//!   published member requires it at exactly the workspace's version (`version = "=X.Y.Z"`), so the crates are
//!   released together and `cargo package` finds a version beside each path; an entry that names a member never
//!   published has no version (a path-only dev-dependency is stripped from a package). Every published member inherits
//!   the workspace's `version`.
//! - **What crates.io requires.** Every published member has a `description` of its own and inherits the workspace's
//!   `license`, `repository` and `rust-version`. `cargo publish --dry-run` only warns on a missing description, and
//!   crates.io refuses the upload.
//! - **The changelog.** `CHANGELOG.md` keeps a changelog: its first `## ` section is `[Unreleased]`, every other is
//!   `[X.Y.Z] - YYYY-MM-DD` (a pre-release suffix allowed), newest first, each with a link reference at the end of the
//!   file; a released section's `### ` subsections are the known ones, in their order, each once; and the workspace's
//!   version, once it is not `0.0.0`, has its section (`docs/releasing.md`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::guides::read;
use super::includes::{meant_to_publish, members};
use super::stability::is_release_version;

/// The `[package]` table and directory of every member, by name.
fn member_packages() -> BTreeMap<String, (PathBuf, toml::Table)> {
    members()
        .into_iter()
        .map(|dir| {
            let manifest: toml::Table = read(dir.join("Cargo.toml").to_str().unwrap())
                .parse()
                .unwrap();
            let package = manifest["package"].as_table().unwrap().clone();
            (package["name"].as_str().unwrap().to_owned(), (dir, package))
        })
        .collect()
}

fn workspace_version() -> String {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    manifest["workspace"]["package"]["version"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// What an internal `[workspace.dependencies]` entry gets wrong: `name = spec`, the member it names published or
/// not, under the workspace version `version`.
fn internal_dependency_problem(
    name: &str,
    spec: &toml::Value,
    published: bool,
    version: &str,
) -> Option<String> {
    let required = spec.get("version").and_then(toml::Value::as_str);
    match (published, required) {
        (true, Some(r)) if r == format!("={version}") => None,
        (true, _) => Some(format!(
            "{name}: a published member, so `version = \"={version}\"` beside its path (ADR-0076)"
        )),
        (false, None) => None,
        (false, Some(_)) => Some(format!(
            "{name}: never published, so no `version`: `cargo package` keeps a dev-dependency with one, and it \
             would not resolve"
        )),
    }
}

#[test]
fn internal_dependencies_require_the_workspace_version_exactly() {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let deps = manifest["workspace"]["dependencies"].as_table().unwrap();
    let version = workspace_version();
    let packages = member_packages();
    let mut problems = Vec::new();
    let mut internal = 0;
    for (name, spec) in deps {
        if spec.get("path").is_none() {
            continue;
        }
        let (_, package) = packages.get(name).unwrap_or_else(|| {
            panic!("[workspace.dependencies] {name} names a path that is no member")
        });
        internal += 1;
        problems.extend(internal_dependency_problem(
            name,
            spec,
            meant_to_publish(package),
            &version,
        ));
    }
    assert!(internal > 1, "no internal [workspace.dependencies] entry");
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn an_internal_dependency_without_the_exact_version_fails() {
    let spec = |text: &str| -> toml::Value { text.parse::<toml::Table>().unwrap()["d"].clone() };
    let pinned = spec("d = { path = \"crates/x\", version = \"=0.1.0\" }");
    let caret = spec("d = { path = \"crates/x\", version = \"0.1.0\" }");
    let path_only = spec("d = { path = \"crates/x\" }");
    assert_eq!(
        internal_dependency_problem("x", &pinned, true, "0.1.0"),
        None
    );
    assert!(internal_dependency_problem("x", &pinned, true, "0.2.0").is_some());
    assert!(internal_dependency_problem("x", &caret, true, "0.1.0").is_some());
    assert!(internal_dependency_problem("x", &path_only, true, "0.1.0").is_some());
    assert_eq!(
        internal_dependency_problem("x", &path_only, false, "0.1.0"),
        None
    );
    assert!(internal_dependency_problem("x", &pinned, false, "0.1.0").is_some());
}

/// What a published member's `[package]` lacks for crates.io: a description, or a field it must inherit.
fn package_problems(package: &toml::Table) -> Vec<String> {
    let mut problems = Vec::new();
    match package.get("description").and_then(toml::Value::as_str) {
        Some(d) if !d.trim().is_empty() => {}
        _ => problems.push("no `description` (crates.io refuses the upload)".to_owned()),
    }
    for field in ["version", "license", "repository", "rust-version"] {
        if package
            .get(field)
            .and_then(|v| v.get("workspace"))
            .and_then(toml::Value::as_bool)
            != Some(true)
        {
            problems.push(format!(
                "`{field}` not inherited (`{field}.workspace = true`)"
            ));
        }
    }
    problems
}

#[test]
fn published_crates_carry_what_crates_io_requires() {
    let mut problems = Vec::new();
    let mut published = 0;
    for (name, (_, package)) in member_packages() {
        if !meant_to_publish(&package) {
            continue;
        }
        published += 1;
        problems.extend(
            package_problems(&package)
                .into_iter()
                .map(|p| format!("{name}: {p}")),
        );
    }
    assert!(published > 1, "no published member");
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn a_package_without_a_description_or_an_inherited_field_fails() {
    let full: toml::Table = "name = \"x\"\nversion.workspace = true\nlicense.workspace = true\n\
                             repository.workspace = true\nrust-version.workspace = true\ndescription = \"X.\"\n"
        .parse()
        .unwrap();
    assert_eq!(package_problems(&full), Vec::<String>::new());
    let mut no_description = full.clone();
    no_description.remove("description");
    assert_eq!(package_problems(&no_description).len(), 1);
    let mut own_version = full.clone();
    own_version.insert(
        "version".to_owned(),
        toml::Value::String("0.1.0".to_owned()),
    );
    assert_eq!(package_problems(&own_version).len(), 1);
}

// --- CHANGELOG.md ---

/// The `### ` subsections a released section may have, in this order (`CHANGELOG.md`'s closing comment).
const SUBSECTIONS: [&str; 7] = [
    "Added",
    "Changed",
    "Deprecated",
    "Removed",
    "Fixed",
    "Security",
    "Format",
];

/// Whether `text` is a date `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// One dot-separated identifier of a pre-release: a number sorts before text (Semantic Versioning 2.0.0, item 11).
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PreIdentifier {
    Number(u64),
    Text(String),
}

/// A version's sort key, as Semantic Versioning orders versions: the numeric core, then a release after its
/// pre-releases, then the pre-release identifiers one by one (numbers as numbers, so `rc.9` < `rc.10`; a shorter list
/// first when the longer starts with it).
fn version_key(version: &str) -> (Vec<u64>, bool, Vec<PreIdentifier>) {
    let (core, pre) = version
        .split_once('-')
        .map_or((version, None), |(c, p)| (c, Some(p)));
    let identifiers = pre
        .unwrap_or_default()
        .split('.')
        .filter(|p| !p.is_empty())
        .map(|p| {
            p.parse()
                .map_or_else(|_| PreIdentifier::Text(p.to_owned()), PreIdentifier::Number)
        })
        .collect();
    (
        core.split('.').map(|p| p.parse().unwrap_or(0)).collect(),
        pre.is_none(),
        identifiers,
    )
}

/// What `CHANGELOG.md` gets wrong (see the module docs). `version` is the workspace's.
fn changelog_problems(changelog: &str, version: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let headings = super::stability::headings(changelog);
    if headings.first() != Some(&"[Unreleased]") {
        problems.push("the first `## ` section is not `[Unreleased]`".to_owned());
    }
    let mut released: Vec<&str> = Vec::new();
    for heading in headings.iter().skip(1) {
        let parsed = heading
            .strip_prefix('[')
            .and_then(|h| h.split_once("] - "))
            .filter(|(v, date)| is_release_version(v) && is_date(date));
        match parsed {
            Some((v, _)) => released.push(v),
            None => problems.push(format!(
                "`## {heading}`: a released section is `## [X.Y.Z] - YYYY-MM-DD`"
            )),
        }
    }
    for pair in released.windows(2) {
        if let [newer, older] = pair
            && version_key(newer) <= version_key(older)
        {
            problems.push(format!("`{newer}` is listed above `{older}`: newest first"));
        }
    }
    for v in std::iter::once("Unreleased").chain(released.iter().copied()) {
        if !changelog
            .lines()
            .any(|l| l.starts_with(&format!("[{v}]: ")))
        {
            problems.push(format!("no link reference `[{v}]: <url>` for its section"));
        }
    }
    for v in &released {
        let body =
            super::stability::section(changelog, headings_of(&headings, v)).unwrap_or_default();
        let subsections: Vec<&str> = body_lines(body)
            .filter_map(|l| l.strip_prefix("### "))
            .map(str::trim)
            .collect();
        let order: Vec<Option<usize>> = subsections
            .iter()
            .map(|s| SUBSECTIONS.iter().position(|k| k == s))
            .collect();
        if order.iter().any(Option::is_none) || order.windows(2).any(|w| w[0] >= w[1]) {
            problems.push(format!(
                "[{v}]: subsections {subsections:?} are not each once, in the order {SUBSECTIONS:?}"
            ));
        }
    }
    if version != "0.0.0" && !released.contains(&version) {
        problems.push(format!(
            "the workspace version {version} has no `## [{version}] - YYYY-MM-DD` section (docs/releasing.md)"
        ));
    }
    problems
}

/// The full heading of the released section of version `v`.
fn headings_of<'a>(headings: &[&'a str], v: &str) -> &'a str {
    headings
        .iter()
        .find(|h| {
            h.strip_prefix('[')
                .is_some_and(|h| h.starts_with(&format!("{v}]")))
        })
        .copied()
        .unwrap_or_default()
}

#[test]
fn the_changelog_keeps_a_changelog() {
    let problems = changelog_problems(&read("CHANGELOG.md"), &workspace_version());
    assert!(problems.is_empty(), "CHANGELOG.md: {problems:#?}");
}

#[test]
fn a_changelog_out_of_shape_fails() {
    let good = "# Changelog\n\n## [Unreleased]\n\n### Added\n- a\n### Added\n- b\n\n\
                ## [0.2.0] - 2027-02-01\n\n### Added\n- c\n### Fixed\n- d\n\n\
                ## [0.1.0-alpha] - 2027-01-01\n\n### Format\n- e\n\n\
                <!--\nSections, in order:\n### Added / ### Changed / ### Format\n-->\n\n\
                [Unreleased]: u\n[0.2.0]: v2\n[0.1.0-alpha]: v1\n";
    // The closing comment and the link references after the oldest section are not its subsections.
    // Unreleased may repeat a subsection while it collects entries; a released section may not.
    assert_eq!(changelog_problems(good, "0.2.0"), Vec::<String>::new());
    assert_eq!(changelog_problems(good, "0.0.0"), Vec::<String>::new());
    // The workspace's version has no section.
    assert_eq!(changelog_problems(good, "0.3.0").len(), 1);
    // A pre-release sorts before its release.
    assert_eq!(
        changelog_problems(good, "0.1.0-alpha"),
        Vec::<String>::new()
    );
    for bad in [
        good.replace("## [Unreleased]", "## Unreleased"),
        good.replace("[0.2.0] - 2027-02-01", "[0.2.0] 2027-02-01"),
        good.replace("[0.2.0] - 2027-02-01", "[0.2] - 2027-02-01"),
        good.replace("[0.2.0] - 2027-02-01", "[0.0.9] - 2027-02-01")
            .replace("[0.2.0]: v2", "[0.0.9]: v2"),
        good.replace("[0.2.0]: v2\n", ""),
        good.replace("### Added\n- c\n### Fixed", "### Fixed\n- c\n### Added"),
        good.replace("### Fixed\n- d", "### Added\n- d"),
        good.replace("### Format\n- e", "### Notes\n- e"),
    ] {
        assert_eq!(changelog_problems(&bad, "0.1.0-alpha").len(), 1, "{bad}");
    }
}

/// The lines of a released section's body that hold its entries: those outside `<!-- ... -->` comments, up to the
/// first link reference (`[X.Y.Z]: <url>`). The file's closing comment, which names the subsections in order, and the
/// link references follow the oldest section, the last one.
fn body_lines(body: &str) -> impl Iterator<Item = &str> {
    let mut in_comment = false;
    body.lines()
        .take_while(|l| !(l.starts_with('[') && l.contains("]: ")))
        .filter(move |l| {
            let starts = l.trim_start().starts_with("<!--");
            let ends = l.contains("-->");
            let inside = in_comment || starts;
            in_comment = inside && !ends;
            !inside
        })
}

#[test]
fn versions_sort_as_semantic_versioning_orders_them() {
    let ordered = [
        "0.1.0-alpha",
        "0.1.0-alpha.1",
        "0.1.0-alpha.beta",
        "0.1.0-beta.2",
        "0.1.0-beta.11",
        "0.1.0-rc.1",
        "0.1.0",
        "0.2.0",
        "0.10.0",
    ];
    for pair in ordered.windows(2) {
        assert!(version_key(pair[0]) < version_key(pair[1]), "{pair:?}");
    }
    let rc = "# C\n\n## [Unreleased]\n\n## [0.1.0-rc.10] - 2027-01-02\n\n## [0.1.0-rc.9] - 2027-01-01\n\n\
              [Unreleased]: u\n[0.1.0-rc.10]: b\n[0.1.0-rc.9]: a\n";
    assert_eq!(changelog_problems(rc, "0.1.0-rc.10"), Vec::<String>::new());
}

/// The status label of a project whose only release is an alpha is "Alpha" (ROADMAP 10.5.27, decided by the
/// maintainer on 2026-12-14): no page of `docs/` or of the website, no website source under `website/src` (`.md`, `.mdx`, `.mjs`, `.ts`,
/// `.astro`, `.json`), no generator of the README, and neither the README, `SECURITY.md`, `SPEC.md` nor the crate
/// docs of `persia` says "pre-alpha" (or "pre alpha"). The ROADMAP, `PROGRESS.md`, the changelog and the ADRs are
/// records of what was said, and are not read.
#[test]
fn no_page_calls_the_project_pre_alpha() {
    use super::includes::files_under;
    let text = |f: &std::path::Path| {
        f.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["md", "mdx", "mjs", "ts", "astro", "json", "rs"].contains(&e))
    };
    let mut files: Vec<PathBuf> = [
        "README.md",
        "SECURITY.md",
        "SPEC.md",
        "website/README.md",
        "website/astro.config.mjs",
        "crates/persia/src/lib.rs",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    // Each directory with a floor well below what it holds today, so an empty scan cannot pass.
    for (dir, least) in [("docs", 50), ("website/src", 50), ("xtask/src/progress", 1)] {
        let found = files_under(std::path::Path::new(dir), text);
        assert!(found.len() >= least, "{dir}: {} files read", found.len());
        files.extend(found);
    }
    files.retain(|f| !f.starts_with("docs/adr"));
    assert!(files.len() > 100, "{} files read", files.len());
    let found: Vec<String> = files
        .iter()
        .filter(|f| {
            let page = read(f.to_str().unwrap()).to_lowercase();
            ["pre-alpha", "pre alpha", "prealpha", "pre_alpha"]
                .iter()
                .any(|label| page.contains(label))
        })
        .map(|f| f.display().to_string())
        .collect();
    assert_eq!(found, Vec::<String>::new(), "a page still says pre-alpha");
}

/// The format versions the changelog's released sections say they write, `(format_major, format_minor)`: the
/// "writes format X.Y" of each section's `### Format`.
fn released_formats(changelog: &str) -> Vec<(String, (u16, u16))> {
    let mut found = Vec::new();
    for section in changelog.split("\n## [").skip(1) {
        let Some((version, _)) = section.split_once(']') else {
            continue;
        };
        if version == "Unreleased" {
            continue;
        }
        let format = section
            .split_once("\n### Format\n")
            .map_or("", |(_, rest)| rest.split("\n### ").next().unwrap_or(""));
        let Some((_, after)) = format.split_once("writes format ") else {
            panic!(
                "the section [{version}] names no format version under ### Format (\"writes format X.Y\")"
            );
        };
        let number: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let (major, minor) = number
            .trim_end_matches('.')
            .split_once('.')
            .unwrap_or_else(|| panic!("[{version}]: `{number}` is not MAJOR.MINOR"));
        found.push((
            version.to_owned(),
            (major.parse().unwrap(), minor.parse().unwrap()),
        ));
    }
    found
}

/// A format version is frozen once a release writes it, a release before 1.0 included (SPEC §15, ROADMAP 10.5.28):
/// `cargo xtask fixtures` refuses to rewrite the directory of every version in its list, and that list is exactly the
/// format versions the changelog's released sections name, so a release cannot leave its format unfrozen.
#[test]
fn every_released_format_version_is_frozen() {
    let changelog = read("CHANGELOG.md");
    let named = released_formats(&changelog);
    assert!(!named.is_empty(), "no released section");
    let mut versions: Vec<(u16, u16)> = named.iter().map(|(_, format)| *format).collect();
    versions.sort_unstable();
    versions.dedup();
    let mut frozen = crate::fixtures::RELEASED.to_vec();
    frozen.sort_unstable();
    assert_eq!(versions, frozen, "{named:?}");
    let two = "# C\n\n## [Unreleased]\n\n## [0.2.0] - 2027-01-01\n\nIt writes format 9.9 in its notice.\n\n### Format\n- **`0.2.0` writes format 1.1**, x\n\n\
               ## [0.1.0] - 2026-01-01\n\n### Added\n- y\n\n### Format\n- `0.1.0` writes format 1.0.\n";
    assert_eq!(
        released_formats(two),
        [("0.2.0".to_owned(), (1, 1)), ("0.1.0".to_owned(), (1, 0))]
    );
}
