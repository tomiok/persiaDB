//! `persia`'s feature-gated tests run in the workspace (ROADMAP 10.5.14, ADR-0076).
//!
//! `persia`'s suites, unit tests and doctests that use `persia::internal`, the test hooks or the async API are gated
//! on the feature they need (`#![cfg(feature = "test-hooks")]`, a `required-features` of a bench), so `cargo test`
//! builds and passes from the crate's package, where no feature is on (`just package-tests`). In the workspace the
//! crate's dev-dependency on itself, `persia = { path = ".", features = [...] }`, turns those features on. Were it to
//! drop one, every suite gated on that feature would compile to nothing in `cargo test --workspace` and still pass.
//! So: every feature a file of `crates/persia` or a target's `required-features` names is turned on by that
//! dev-dependency, directly or through `[features]`. [`OPT_IN`] lists the features a command line turns on instead.
//!
//! The other direction, a suite that uses a gated item without its gate, does not build from the package:
//! `just package-tests` (CI's `package-tests` job) fails on it, with no feature or with one of the sets of features
//! its `for features in ...; do` line lists. A gate that leaves out one of the features its suite needs only fails
//! with exactly the gate's features on, so that line must list every set `[features]` allows outside [`OPT_IN`],
//! which the second check here holds it to.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::guides::read;
use super::includes::rust_files;
use crate::miri_filters::without_comments;

const PERSIA: &str = "crates/persia";

/// Features no dev-dependency turns on: `slow` is the nightly run's `--features slow` (CLAUDE.md "Commands").
const OPT_IN: &[&str] = &["slow"];

/// The features `code` names as `feature = "<name>"` outside its comments.
fn features_named(code: &str) -> BTreeSet<String> {
    let code: String = without_comments(code)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    code.split(r#"feature=""#)
        .skip(1)
        .filter_map(|rest| rest.split_once('"'))
        .map(|(name, _)| name.to_owned())
        .collect()
}

/// `set` with every feature it implies through `manifest`'s `[features]`.
fn closure(manifest: &toml::Table, set: &BTreeSet<String>) -> BTreeSet<String> {
    let mut pending: Vec<String> = set.iter().cloned().collect();
    let mut on = BTreeSet::new();
    while let Some(feature) = pending.pop() {
        let implied = manifest
            .get("features")
            .and_then(|f| f.get(&feature))
            .and_then(toml::Value::as_array);
        pending.extend(
            implied
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
                .map(str::to_owned),
        );
        on.insert(feature);
    }
    on
}

/// The features the crate `name`'s dev-dependency on itself turns on in `manifest`, with those they imply through
/// `[features]`; empty when there is no such dev-dependency.
fn turned_on_for_tests(name: &str, manifest: &toml::Table) -> BTreeSet<String> {
    let listed = manifest
        .get("dev-dependencies")
        .and_then(|deps| deps.get(name))
        .and_then(|spec| spec.get("features"))
        .and_then(toml::Value::as_array);
    let listed = listed
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .map(str::to_owned)
        .collect();
    closure(manifest, &listed)
}

/// The gates of the crate `name` that its dev-dependency on itself does not turn on: for each feature that `files`
/// (path, text) or a target's `required-features` names, outside [`OPT_IN`], the places that name it.
fn gates_not_turned_on(
    name: &str,
    manifest: &toml::Table,
    files: &[(String, String)],
) -> Vec<String> {
    let mut named: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (path, text) in files {
        for feature in features_named(text) {
            named.entry(feature).or_default().push(path.clone());
        }
    }
    for kind in ["test", "bench", "example"] {
        let targets = manifest.get(kind).and_then(toml::Value::as_array);
        for target in targets.into_iter().flatten() {
            let required = target
                .get("required-features")
                .and_then(toml::Value::as_array);
            for feature in required.into_iter().flatten() {
                named
                    .entry(feature.as_str().unwrap().to_owned())
                    .or_default()
                    .push(format!("[[{kind}]] {}", target["name"].as_str().unwrap()));
            }
        }
    }
    let on = turned_on_for_tests(name, manifest);
    named
        .into_iter()
        .filter(|(feature, _)| !on.contains(feature) && !OPT_IN.contains(&feature.as_str()))
        .map(|(feature, places)| {
            format!(
                "`{feature}` gates {}, and {name}'s dev-dependency on itself does not turn it on: what it gates \
                 would compile to nothing in the workspace's test runs",
                places.join(", ")
            )
        })
        .collect()
}

/// Every set of features a build of `manifest`'s crate can have on besides none: each non-empty choice of its
/// `[features]` outside [`OPT_IN`], with what the choice implies, once.
fn feature_sets(manifest: &toml::Table) -> BTreeSet<BTreeSet<String>> {
    let features: Vec<&String> = manifest
        .get("features")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(toml::Table::keys)
        .filter(|feature| !OPT_IN.contains(&feature.as_str()))
        .collect();
    (1u32..1 << features.len())
        .map(|choice| {
            let chosen = features
                .iter()
                .enumerate()
                .filter(|(i, _)| choice & (1 << i) != 0)
                .map(|(_, feature)| (*feature).clone())
                .collect();
            closure(manifest, &chosen)
        })
        .collect()
}

/// The sets of features the `package-tests` recipe of `justfile` type-checks the package with: the words of its
/// `for features in <set> <set> ...; do` line, each a comma-separated list. `None` without exactly one such line.
fn recipe_feature_sets(justfile: &str) -> Option<Vec<BTreeSet<String>>> {
    let mut lines = justfile.lines().filter_map(|line| {
        line.trim()
            .strip_prefix("for features in ")?
            .strip_suffix("; do")
    });
    let (line, None) = (lines.next()?, lines.next()) else {
        return None;
    };
    Some(
        line.split_whitespace()
            .map(|set| set.split(',').map(str::to_owned).collect())
            .collect(),
    )
}

/// What is wrong with the sets of features `justfile`'s `package-tests` checks, against `manifest`'s `[features]`.
fn recipe_problems(manifest: &toml::Table, justfile: &str) -> Vec<String> {
    let Some(listed) = recipe_feature_sets(justfile) else {
        return vec![
            "justfile: expected one `for features in ...; do` line, in `package-tests`".to_owned(),
        ];
    };
    let known = manifest.get("features").and_then(toml::Value::as_table);
    let mut problems: Vec<String> = listed
        .iter()
        .flatten()
        .filter(|feature| known.is_none_or(|known| !known.contains_key(*feature)))
        .map(|feature| {
            format!("justfile: `package-tests` names `{feature}`, no feature of the crate")
        })
        .collect();
    let checked: BTreeSet<BTreeSet<String>> =
        listed.iter().map(|set| closure(manifest, set)).collect();
    for set in feature_sets(manifest).difference(&checked) {
        let set: Vec<&str> = set.iter().map(String::as_str).collect();
        problems.push(format!(
            "justfile: `package-tests` builds the package with no set of features that turns on exactly {}: a \
             gate on them that leaves out a feature its suite needs would pass",
            set.join(", ")
        ));
    }
    problems
}

fn persia_manifest() -> toml::Table {
    read("crates/persia/Cargo.toml").parse().unwrap()
}

#[test]
fn persias_dev_dependency_on_itself_turns_on_every_feature_its_tests_are_gated_on() {
    let manifest = persia_manifest();
    let files: Vec<(String, String)> = rust_files(Path::new(PERSIA))
        .into_iter()
        .map(|file| {
            let path = file.to_str().unwrap().to_owned();
            let text = read(&path);
            (path, text)
        })
        .collect();
    let found = gates_not_turned_on("persia", &manifest, &files);
    assert!(found.is_empty(), "{found:#?}");
    // Not vacuous, on the real files: the suites are gated, on each of the three features.
    let suites = Path::new(PERSIA).join("tests");
    let gated = |feature: &str| {
        files
            .iter()
            .filter(|(path, text)| {
                Path::new(path).starts_with(&suites) && features_named(text).contains(feature)
            })
            .count()
    };
    assert!(gated("internal") > 0 && gated("test-hooks") > 0 && gated("async") > 0);
    // And the dev-dependency is what turns them on: without it each of them is reported.
    let mut bare = manifest.clone();
    bare.remove("dev-dependencies");
    let found = gates_not_turned_on("persia", &bare, &files);
    for feature in ["async", "internal", "test-hooks"] {
        let reported = format!("`{feature}` gates ");
        assert!(
            found.iter().any(|problem| problem.starts_with(&reported)),
            "{feature}: {found:#?}"
        );
    }
}

#[test]
fn a_gate_on_a_feature_the_dev_dependency_leaves_off_is_reported() {
    let manifest: toml::Table = r#"
        [dev-dependencies]
        persia = { path = ".", features = ["test-hooks"] }
        [features]
        async = []
        slow = []
        internal = []
        test-hooks = ["internal"]
        [[bench]]
        name = "search"
        required-features = ["test-hooks"]
        [[bench]]
        name = "pool"
        required-features = ["async"]
    "#
    .parse()
    .unwrap();
    let file = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let files = [
        // `internal` is on through `test-hooks`; a feature named in a comment gates nothing; `slow` is opt-in.
        file(
            "tests/a.rs",
            "#![cfg(feature = \"internal\")]\n// feature = \"gone\"\n",
        ),
        file(
            "tests/b.rs",
            "#![cfg( all(feature = \"test-hooks\", feature=\"slow\") )]",
        ),
        file(
            "tests/c.rs",
            "#![cfg(all(feature = \"async\", feature = \"test-hooks\"))]",
        ),
    ];
    let found = gates_not_turned_on("persia", &manifest, &files);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0]
            .starts_with("`async` gates tests/c.rs, [[bench]] pool, and persia's dev-dependency"),
        "{found:?}"
    );
}

#[test]
fn the_package_recipe_checks_every_set_of_persias_features() {
    let manifest = persia_manifest();
    let problems = recipe_problems(&manifest, &read("justfile"));
    assert!(problems.is_empty(), "{problems:#?}");
    // Not vacuous: `persia` has features that imply others, and sets that differ.
    assert!(feature_sets(&manifest).len() > 3);
}

#[test]
fn a_recipe_that_leaves_out_a_set_of_features_is_reported() {
    let manifest: toml::Table = r#"
        [features]
        async = []
        slow = []
        internal = []
        test-hooks = ["internal"]
    "#
    .parse()
    .unwrap();
    let recipe = |sets: &str| format!("package-tests:\n    for features in {sets}; do\n    done\n");
    let all = "async internal async,internal test-hooks test-hooks,async";
    assert_eq!(recipe_problems(&manifest, &recipe(all)), [""; 0]);
    // The same sets spelled otherwise: `internal,test-hooks` is `test-hooks`.
    let respelled = "async internal internal,async internal,test-hooks async,internal,test-hooks";
    assert_eq!(recipe_problems(&manifest, &recipe(respelled)), [""; 0]);
    // `test-hooks` alone is where a gate on it that needs `async` too fails.
    let found = recipe_problems(
        &manifest,
        &recipe("async internal async,internal test-hooks,async"),
    );
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].contains("exactly internal, test-hooks:"),
        "{found:?}"
    );
    // A name that is no feature, no line, and two lines.
    let found = recipe_problems(&manifest, &recipe(&format!("{all} hooks")));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].contains("names `hooks`"), "{found:?}");
    assert_eq!(recipe_problems(&manifest, "package-tests:\n").len(), 1);
    let twice = format!("{}{}", recipe(all), recipe(all));
    assert_eq!(recipe_problems(&manifest, &twice).len(), 1);
}
