//! `cargo xtask check-deps`: enforce the dependency rules in CLAUDE.md ("Architecture", "Dependencies").
//!
//! Internal crates: every workspace member must appear in [`ALLOWED`] and may only depend on the crates
//! listed for it. Normal and build dependencies use that list; dev-dependencies may also use
//! `persia-testutil`, which is never a normal or build dependency. Three dev-only exceptions: `persia` may use
//! `persia-storage` (crash tests drive `SimFs`) and itself (its tests turn on its `test-hooks` feature), and
//! `persia-cloud` may use `persia-engine` (its emulator tests write a database).
//!
//! External crates: every direct dependency must be declared in the root `[workspace.dependencies]`
//! (the allowed list) and inherited with `.workspace = true`, so versions live in one place. Tiers:
//! [`BINARY_ONLY`] crates only in [`BINARIES`] (or as dev-dependencies), [`DEV_ONLY`] crates only as
//! dev-dependencies, [`TOOLING_ONLY`] crates only in `xtask`, [`SYS_ONLY`] crates only in `persia-storage`, [`CLOUD_ONLY`]
//! crates only in the crates listed for each (ADR-0078). Build scripts are not allowed.
//! Async runtimes: none in the resolved graph of the embedded stack, dev-dependencies included ([`no_async`],
//! ROADMAP 0.6.11, ADR-0064); `persia-server` may use one.
//! Licenses, advisories and banned crates in the full graph are cargo-deny's job (`deny.toml`).

mod no_async;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const TESTUTIL: &str = "persia-testutil";
const XTASK: &str = "xtask";

/// Direct internal dependencies each crate may have. Layers may not be skipped:
/// e.g. `persia` reaches persia-format only through persia-engine / persia-blob.
const ALLOWED: &[(&str, &[&str])] = &[
    ("persia-format", &[]),
    ("persia-storage", &["persia-format"]),
    ("persia-analysis", &[]),
    (
        "persia-engine",
        &["persia-format", "persia-storage", "persia-analysis"],
    ),
    ("persia-blob", &["persia-format", "persia-storage"]),
    ("persia", &["persia-engine", "persia-blob"]),
    ("persia-proto", &[]),
    ("persia-server", &["persia", "persia-proto"]),
    // ADR-0020: the operator tool calls storage maintenance and the segment reader directly.
    (
        "persia-cli",
        &["persia", "persia-storage", "persia-engine", "persia-format"],
    ),
    // Never published (ROADMAP 10.1.42): doctests of the website guides and checks of docs/ against `persia`'s public
    // API, as a dev-dependency only.
    ("persia-docs", &["persia"]),
    // Never published (ROADMAP 10.1.55): the engine tests that need `persia-testutil`, as dev-dependencies only; the
    // analysis registry and the simulated container file are what those tests drive the engine with.
    (
        "persia-engine-tests",
        &["persia-engine", "persia-analysis", "persia-storage"],
    ),
    // ADR-0078: the cloud backends, a synchronous `Storage` over object_store; no crate depends on it yet (ROADMAP 12.1.13).
    (CLOUD_CRATE, &["persia-storage"]),
    (TESTUTIL, &[]),
    (XTASK, &["persia-format"]),
];

const BINARIES: &[&str] = &["persia-server", "persia-cli", XTASK];
const BINARY_ONLY: &[&str] = &["clap", "anyhow", "tracing-subscriber"];
const DEV_ONLY: &[&str] = &[
    "proptest",
    "criterion",
    "insta",
    "tempfile",
    "testcontainers",
    "hdrhistogram",
];
/// Repo tooling: `toml` (ADR-0003), and `cargo xtask proto`'s protobuf compiler and code generator (ADR-0079).
const TOOLING_ONLY: &[&str] = &["toml", "protox", "tonic-prost-build"];
/// Raw OS bindings (ADR-0021): only `persia-storage`, whose `sys` module wraps them, may depend on them directly.
const SYS_ONLY: &[&str] = &["libc", "windows-sys"];
const SYS_CRATE: &str = "persia-storage";
/// The cloud backends' crate (ADR-0078): the only library that may use the [`CLOUD_ONLY`] crates.
const CLOUD_CRATE: &str = "persia-cloud";
/// Cloud I/O (ADR-0078), with the crates that may depend on each, as any kind of dependency: `object_store` and the HTTP
/// and TLS stack Persia builds for it in `persia-cloud` only (rustls also in the binaries, for the server's TLS, and
/// http-body in `persia-server`, for the body of a response, ADR-0079 item 16), tokio
/// in `persia-cloud` and `persia-server`, and tokio-rustls in `persia-server` only, for the TLS handshake of its own
/// listener (ADR-0080). The embedded stack never reaches a runtime ([`no_async`]).
const CLOUD_ONLY: &[(&str, &[&str])] = &[
    ("http-body", &[CLOUD_CRATE, "persia-server"]),
    ("object_store", &[CLOUD_CRATE]),
    ("reqwest", &[CLOUD_CRATE]),
    ("ring", &[CLOUD_CRATE]),
    ("rustls", &[CLOUD_CRATE, "persia-server", "persia-cli"]),
    ("tokio", &[CLOUD_CRATE, "persia-server"]),
    ("tokio-rustls", &["persia-server"]),
];

const DEP_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// The subset of `cargo metadata --format-version 1 --no-deps` this check reads.
#[derive(Debug, Deserialize)]
pub(crate) struct Metadata {
    packages: Vec<Package>,
}

#[derive(Debug, Deserialize)]
struct Package {
    name: String,
    #[serde(default)]
    dependencies: Vec<Dependency>,
    #[serde(default)]
    targets: Vec<Target>,
    #[serde(default)]
    manifest_path: String,
}

#[derive(Debug, Deserialize)]
struct Dependency {
    /// The real package name, even when the dependency is renamed.
    name: String,
    /// `None` for normal dependencies, else `"dev"` or `"build"`.
    kind: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Target {
    kind: Vec<String>,
    src_path: String,
}

fn allowed_internal(krate: &str) -> Option<&'static [&'static str]> {
    ALLOWED
        .iter()
        .find(|(name, _)| *name == krate)
        .map(|(_, deps)| *deps)
}

fn external_violation(
    krate: &str,
    target: &str,
    kind: &str,
    external: &BTreeSet<String>,
) -> Option<&'static str> {
    if !external.contains(target) {
        Some("not in [workspace.dependencies] (allowed list)")
    } else if DEV_ONLY.contains(&target) && kind != "dev" {
        Some("dev-only crate used outside [dev-dependencies]")
    } else if BINARY_ONLY.contains(&target) && kind != "dev" && !BINARIES.contains(&krate) {
        Some("binary-only crate used by a library")
    } else if TOOLING_ONLY.contains(&target) && krate != XTASK {
        Some("tooling-only crate used outside xtask")
    } else if SYS_ONLY.contains(&target) && krate != SYS_CRATE {
        Some("OS bindings used outside persia-storage (ADR-0021)")
    } else if CLOUD_ONLY
        .iter()
        .any(|(name, crates)| *name == target && !crates.contains(&krate))
    {
        Some("cloud I/O crate used outside the crates ADR-0078 and ADR-0080 list")
    } else {
        None
    }
}

/// Internal-direction and external-allowlist violations, one message per offending edge.
pub(crate) fn violations(metadata: &Metadata, external: &BTreeSet<String>) -> Vec<String> {
    let members: BTreeSet<&str> = metadata.packages.iter().map(|p| p.name.as_str()).collect();
    let mut errors: Vec<String> = members
        .iter()
        .filter(|name| allowed_internal(name).is_none())
        .map(|name| format!("{name}: workspace member is not listed in xtask check-deps ALLOWED"))
        .collect();

    let mut packages: Vec<&Package> = metadata.packages.iter().collect();
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    for pkg in packages {
        let Some(allowed) = allowed_internal(&pkg.name) else {
            continue; // already reported above
        };
        for dep in &pkg.dependencies {
            let target = dep.name.as_str();
            let kind = dep.kind.as_deref().unwrap_or("normal");
            if !members.contains(target) {
                let problem = if target.starts_with("persia") {
                    // Internal crates outside the workspace (e.g. a future sdk/rust) must be added deliberately.
                    Some("internal crate outside the workspace")
                } else {
                    external_violation(&pkg.name, target, kind, external)
                };
                if let Some(problem) = problem {
                    errors.push(format!("{} -> {target} ({kind}): {problem}", pkg.name));
                }
                continue;
            }
            let ok = allowed.contains(&target)
                || (kind == "dev" && target == TESTUTIL && pkg.name != TESTUTIL)
                // Crash tests of blob GC (`persia` tests) drive `SimFs`. A normal dependency stays forbidden:
                // `persia` reaches storage through the engine and the blob crate (ROADMAP 9.4.6, 9.5.9).
                || (kind == "dev" && pkg.name == "persia" && target == "persia-storage")
                // `persia`'s own tests turn on its `test-hooks` feature through a dev-dependency on itself: the hooks stay out
                // of the default public API (ADR-0063). No other crate may depend on itself.
                || (kind == "dev" && pkg.name == "persia" && target == "persia")
                // The emulator tests write a database to real servers (ROADMAP 12.3.2). The engine itself never
                // depends on a backend.
                || (kind == "dev" && pkg.name == CLOUD_CRATE && target == "persia-engine");
            if !ok {
                errors.push(format!("{} -> {target} ({kind}): not allowed", pkg.name));
            }
        }
    }
    errors
}

/// Build scripts are not allowed (CLAUDE.md "Dependencies"): generated code is committed and checked in CI.
pub(crate) fn build_scripts(metadata: &Metadata) -> Vec<String> {
    let mut packages: Vec<&Package> = metadata.packages.iter().collect();
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    packages
        .iter()
        .flat_map(|pkg| {
            pkg.targets
                .iter()
                .filter(|t| t.kind.iter().any(|k| k == "custom-build"))
                .map(move |t| {
                    format!(
                        "{}: has a build script ({}); commit generated code instead",
                        pkg.name, t.src_path
                    )
                })
        })
        .collect()
}

/// All dependency tables of a member manifest, including target-specific ones.
fn dependency_tables(manifest: &toml::Table) -> Vec<(String, &toml::Table)> {
    let mut tables: Vec<(String, &toml::Table)> = DEP_TABLES
        .iter()
        .filter_map(|t| {
            manifest
                .get(*t)
                .and_then(toml::Value::as_table)
                .map(|deps| ((*t).to_owned(), deps))
        })
        .collect();
    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for (cfg, section) in targets {
            for t in DEP_TABLES {
                if let Some(deps) = section.get(t).and_then(toml::Value::as_table) {
                    tables.push((format!("target.'{cfg}'.{t}"), deps));
                }
            }
        }
    }
    tables
}

/// Dependencies that do not use `.workspace = true` (versions and features must live in the root). One exception: a
/// crate's dev-dependency on itself, `name = { path = ".", features = [...] }`, which turns on the features its own
/// tests need. It must be path-only: `cargo package` strips a dev-dependency without a version, while one with a
/// version would have to resolve on crates.io before the crate's first publish (ROADMAP 10.5.1).
pub(crate) fn not_inherited(krate: &str, manifest: &toml::Table) -> Vec<String> {
    dependency_tables(manifest)
        .into_iter()
        .flat_map(|(table, deps)| {
            let dev = table.ends_with("dev-dependencies");
            deps.iter()
                .filter(move |(dep, spec)| {
                    spec.get("workspace").and_then(toml::Value::as_bool) != Some(true)
                        && !(dev && is_self_path(krate, dep, spec))
                })
                .map(move |(dep, _)| {
                    format!("{krate} -> {dep} ([{table}]): must be `{dep}.workspace = true`")
                })
        })
        .collect()
}

/// Whether `dep = spec` names the crate `krate` itself by `path = "."`, with no version, registry, rename or source.
fn is_self_path(krate: &str, dep: &str, spec: &toml::Value) -> bool {
    let Some(spec) = spec.as_table() else {
        return false;
    };
    dep == krate
        && spec.get("path").and_then(toml::Value::as_str) == Some(".")
        && spec
            .keys()
            .all(|k| matches!(k.as_str(), "path" | "features" | "default-features"))
}

/// Names declared in the root `[workspace.dependencies]`.
pub(crate) fn workspace_dependencies(root_manifest: &toml::Table) -> Result<BTreeSet<String>> {
    let deps = root_manifest
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(toml::Value::as_table)
        .context("root Cargo.toml has no [workspace.dependencies]")?;
    Ok(deps.keys().cloned().collect())
}

fn read_toml(path: &Path) -> Result<toml::Table> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    text.parse()
        .with_context(|| format!("parsing {}", path.display()))
}

/// `cargo metadata` for the workspace at `root`, with `extra` arguments.
fn cargo_metadata(root: &Path, extra: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
        .args(["metadata", "--format-version", "1"])
        .args(extra)
        .current_dir(root)
        .output()
        .context("running cargo metadata")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(output.stdout)
}

/// Runs the check on the workspace at `root`; prints violations and returns whether it passed.
pub(crate) fn run(root: &Path) -> Result<bool> {
    let metadata: Metadata = serde_json::from_slice(&cargo_metadata(root, &["--no-deps"])?)
        .context("parsing cargo metadata")?;

    let external = workspace_dependencies(&read_toml(&root.join("Cargo.toml"))?)?;
    let mut errors = violations(&metadata, &external);
    errors.extend(build_scripts(&metadata));
    // The resolved graph, every feature and every platform included: where a runtime would arrive transitively.
    let graph: no_async::Graph =
        serde_json::from_slice(&cargo_metadata(root, &["--all-features"])?)
            .context("parsing cargo metadata (resolved graph)")?;
    errors.extend(no_async::violations(&graph));
    for pkg in &metadata.packages {
        errors.extend(not_inherited(
            &pkg.name,
            &read_toml(Path::new(&pkg.manifest_path))?,
        ));
    }

    if errors.is_empty() {
        println!("dependency rules OK ({} crates)", ALLOWED.len());
        return Ok(true);
    }
    eprintln!("Dependency rule violations (see CLAUDE.md \"Architecture\" and \"Dependencies\"):");
    for e in &errors {
        eprintln!("  {e}");
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A workspace with every ALLOWED crate plus `extra`; `edges` are (from, to, kind).
    fn metadata(edges: &[(&str, &str, Option<&str>)], extra: &[&str]) -> Metadata {
        let names = ALLOWED.iter().map(|(n, _)| *n).chain(extra.iter().copied());
        Metadata {
            packages: names
                .map(|name| Package {
                    name: name.to_owned(),
                    dependencies: edges
                        .iter()
                        .filter(|(from, _, _)| *from == name)
                        .map(|(_, to, kind)| Dependency {
                            name: (*to).to_owned(),
                            kind: kind.map(str::to_owned),
                        })
                        .collect(),
                    targets: Vec::new(),
                    manifest_path: String::new(),
                })
                .collect(),
        }
    }

    fn ext(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn every_allowed_edge_passes() {
        let edges: Vec<_> = ALLOWED
            .iter()
            .flat_map(|(from, tos)| tos.iter().map(move |to| (*from, *to, None)))
            .collect();
        assert_eq!(
            violations(&metadata(&edges, &[]), &ext(&[])),
            Vec::<String>::new()
        );
    }

    #[test]
    fn upward_edge_rejected() {
        let md = metadata(&[("persia-format", "persia-engine", None)], &[]);
        assert_eq!(
            violations(&md, &ext(&[])),
            ["persia-format -> persia-engine (normal): not allowed"]
        );
    }

    #[test]
    fn layer_skip_rejected() {
        let md = metadata(&[("persia", "persia-format", None)], &[]);
        assert_eq!(
            violations(&md, &ext(&[])),
            ["persia -> persia-format (normal): not allowed"]
        );
    }

    #[test]
    fn engine_must_not_depend_on_blob() {
        assert_ne!(
            violations(
                &metadata(&[("persia-engine", "persia-blob", None)], &[]),
                &ext(&[])
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn build_and_dev_edges_follow_direction_rules() {
        let md = metadata(&[("persia-storage", "persia-engine", Some("build"))], &[]);
        assert_eq!(
            violations(&md, &ext(&[])),
            ["persia-storage -> persia-engine (build): not allowed"]
        );
        let md = metadata(&[("persia-format", "persia-engine", Some("dev"))], &[]);
        assert_ne!(violations(&md, &ext(&[])), Vec::<String>::new());
    }

    #[test]
    fn persia_may_depend_on_storage_only_in_tests() {
        assert_eq!(
            violations(
                &metadata(&[("persia", "persia-storage", Some("dev"))], &[]),
                &ext(&[])
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            violations(
                &metadata(&[("persia", "persia-storage", None)], &[]),
                &ext(&[])
            ),
            ["persia -> persia-storage (normal): not allowed"]
        );
    }

    #[test]
    fn testutil_is_dev_only() {
        assert_eq!(
            violations(
                &metadata(&[("persia-engine", TESTUTIL, Some("dev"))], &[]),
                &ext(&[])
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            violations(
                &metadata(&[("persia-engine", TESTUTIL, None)], &[]),
                &ext(&[])
            ),
            [format!("persia-engine -> {TESTUTIL} (normal): not allowed")]
        );
    }

    #[test]
    fn self_dev_dependency_rejected() {
        assert_ne!(
            violations(
                &metadata(&[("persia-engine", "persia-engine", Some("dev"))], &[]),
                &ext(&[])
            ),
            Vec::<String>::new()
        );
        assert_ne!(
            violations(
                &metadata(&[(TESTUTIL, TESTUTIL, Some("dev"))], &[]),
                &ext(&[])
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn persia_may_dev_depend_on_itself_for_its_test_hooks() {
        assert_eq!(
            violations(
                &metadata(&[("persia", "persia", Some("dev"))], &[]),
                &ext(&[])
            ),
            Vec::<String>::new()
        );
        for kind in [None, Some("build")] {
            assert_ne!(
                violations(&metadata(&[("persia", "persia", kind)], &[]), &ext(&[])),
                Vec::<String>::new(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn unlisted_member_reported_once() {
        let md = metadata(&[("persia-new", "persia-server", None)], &["persia-new"]);
        assert_eq!(
            violations(&md, &ext(&[])),
            ["persia-new: workspace member is not listed in xtask check-deps ALLOWED"]
        );
    }

    #[test]
    fn internal_crate_outside_workspace_rejected() {
        let md = metadata(&[("persia-server", "persia-client", None)], &[]);
        assert_eq!(
            violations(&md, &ext(&[])),
            ["persia-server -> persia-client (normal): internal crate outside the workspace"]
        );
    }

    #[test]
    fn external_dependencies_must_be_on_the_allowed_list() {
        assert_eq!(
            violations(
                &metadata(&[("persia-format", "zstd", None)], &[]),
                &ext(&["zstd"])
            ),
            Vec::<String>::new()
        );
        for kind in [None, Some("dev"), Some("build")] {
            let md = metadata(&[("persia-format", "left-pad", kind)], &[]);
            let kind = kind.unwrap_or("normal");
            assert_eq!(
                violations(&md, &ext(&["zstd"])),
                [format!(
                    "persia-format -> left-pad ({kind}): not in [workspace.dependencies] (allowed list)"
                )]
            );
        }
    }

    #[test]
    fn binary_only_crates_stay_out_of_libraries() {
        let md = metadata(&[("persia-engine", "anyhow", None)], &[]);
        assert_eq!(
            violations(&md, &ext(&["anyhow"])),
            ["persia-engine -> anyhow (normal): binary-only crate used by a library"]
        );
        let md = metadata(
            &[
                ("persia-cli", "clap", None),
                ("xtask", "anyhow", None),
                ("persia-engine", "anyhow", Some("dev")),
            ],
            &[],
        );
        assert_eq!(
            violations(&md, &ext(&["clap", "anyhow"])),
            Vec::<String>::new()
        );
    }

    #[test]
    fn dev_only_crates_stay_in_dev_dependencies() {
        for (krate, kind) in [
            ("persia-format", None),
            ("persia-format", Some("build")),
            ("persia-server", None),
        ] {
            assert_ne!(
                violations(
                    &metadata(&[(krate, "proptest", kind)], &[]),
                    &ext(&["proptest"])
                ),
                Vec::<String>::new()
            );
        }
        assert_eq!(
            violations(
                &metadata(&[("persia-format", "proptest", Some("dev"))], &[]),
                &ext(&["proptest"])
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn tooling_only_crates_stay_in_xtask() {
        assert_eq!(
            violations(&metadata(&[("xtask", "toml", None)], &[]), &ext(&["toml"])),
            Vec::<String>::new()
        );
        assert_eq!(
            violations(
                &metadata(&[("persia-cli", "toml", None)], &[]),
                &ext(&["toml"])
            ),
            ["persia-cli -> toml (normal): tooling-only crate used outside xtask"]
        );
    }

    #[test]
    fn os_bindings_stay_in_persia_storage() {
        let ext = ext(&["libc", "windows-sys"]);
        assert_eq!(
            violations(&metadata(&[("persia-storage", "libc", None)], &[]), &ext),
            Vec::<String>::new()
        );
        assert_eq!(
            violations(
                &metadata(&[("persia-engine", "windows-sys", None)], &[]),
                &ext
            ),
            [
                "persia-engine -> windows-sys (normal): OS bindings used outside persia-storage (ADR-0021)"
            ]
        );
        // Not even as a dev-dependency (ADR-0021).
        assert_eq!(
            violations(
                &metadata(&[("persia-engine", "libc", Some("dev"))], &[]),
                &ext
            ),
            ["persia-engine -> libc (dev): OS bindings used outside persia-storage (ADR-0021)"]
        );
    }

    #[test]
    fn cloud_crates_stay_where_adr_0078_puts_them() {
        let ext = ext(&[
            "http-body",
            "object_store",
            "reqwest",
            "ring",
            "rustls",
            "tokio",
            "tokio-rustls",
        ]);
        let md = metadata(
            &[
                ("persia-cloud", "http-body", None),
                ("persia-cloud", "object_store", None),
                ("persia-cloud", "reqwest", None),
                ("persia-cloud", "ring", None),
                ("persia-cloud", "rustls", None),
                ("persia-cloud", "tokio", None),
                ("persia-server", "tokio", None),
                ("persia-server", "rustls", None),
                ("persia-server", "tokio-rustls", None),
                ("persia-server", "http-body", None),
                ("persia-cli", "rustls", None),
            ],
            &[],
        );
        assert_eq!(violations(&md, &ext), Vec::<String>::new());
        for (krate, target, kind) in [
            ("persia-storage", "object_store", None),
            ("persia-engine", "tokio", Some("dev")),
            ("persia-blob", "http-body", None),
            ("persia-server", "object_store", None),
            ("persia", "reqwest", None),
            ("persia-blob", "ring", Some("build")),
            ("persia-storage", "rustls", None),
            ("xtask", "tokio", None),
            // The TLS handshake is the server's alone (ADR-0080): not the cloud crate's, not the CLI's.
            ("persia-cloud", "tokio-rustls", None),
            ("persia-cli", "tokio-rustls", None),
        ] {
            let md = metadata(&[(krate, target, kind)], &[]);
            let kind = kind.unwrap_or("normal");
            assert_eq!(
                violations(&md, &ext),
                [format!(
                    "{krate} -> {target} ({kind}): cloud I/O crate used outside the crates ADR-0078 and ADR-0080 list"
                )]
            );
        }
        // The crate itself may depend only on persia-storage among the internal crates.
        let md = metadata(&[("persia-cloud", "persia-engine", None)], &[]);
        assert_eq!(
            violations(&md, &ext),
            ["persia-cloud -> persia-engine (normal): not allowed"]
        );
        // Its tests may write a database.
        let md = metadata(&[("persia-cloud", "persia-engine", Some("dev"))], &[]);
        assert_eq!(violations(&md, &ext), Vec::<String>::new());
    }

    #[test]
    fn tiers_are_on_the_real_allowed_list() {
        let root: toml::Table = include_str!("../../Cargo.toml").parse().unwrap();
        let external = workspace_dependencies(&root).unwrap();
        for name in BINARY_ONLY
            .iter()
            .chain(DEV_ONLY)
            .chain(TOOLING_ONLY)
            .chain(SYS_ONLY)
            .chain(CLOUD_ONLY.iter().map(|(name, _)| name))
        {
            assert!(
                external.contains(*name),
                "{name} missing from [workspace.dependencies]"
            );
        }
    }

    #[test]
    fn build_scripts_rejected() {
        let mut md = metadata(&[], &[]);
        md.packages[0].targets = vec![
            Target {
                kind: vec!["lib".into()],
                src_path: "/f/src/lib.rs".into(),
            },
            Target {
                kind: vec!["custom-build".into()],
                src_path: "/f/build.rs".into(),
            },
        ];
        assert_eq!(
            build_scripts(&md),
            ["persia-format: has a build script (/f/build.rs); commit generated code instead"]
        );
    }

    #[test]
    fn inherited_dependencies_pass() {
        let manifest: toml::Table = r#"
            [dependencies]
            zstd.workspace = true
            serde = { workspace = true, features = ["rc"] }
            [target.'cfg(unix)'.dependencies]
            memmap2.workspace = true
        "#
        .parse()
        .unwrap();
        assert_eq!(
            not_inherited("persia-format", &manifest),
            Vec::<String>::new()
        );
    }

    #[test]
    fn direct_versions_rejected_in_every_table() {
        let manifest: toml::Table = r#"
            [dependencies]
            zstd = "0.13"
            [dev-dependencies]
            proptest = { version = "1" }
            [build-dependencies]
            cc = { git = "https://example.com/cc" }
            [target.'cfg(unix)'.dependencies]
            libc = "0.2"
        "#
        .parse()
        .unwrap();
        assert_eq!(
            not_inherited("persia-format", &manifest),
            [
                "persia-format -> zstd ([dependencies]): must be `zstd.workspace = true`",
                "persia-format -> proptest ([dev-dependencies]): must be `proptest.workspace = true`",
                "persia-format -> cc ([build-dependencies]): must be `cc.workspace = true`",
                "persia-format -> libc ([target.'cfg(unix)'.dependencies]): must be `libc.workspace = true`",
            ]
        );
    }
    #[test]
    fn a_path_only_dev_dependency_on_the_crate_itself_passes() {
        let manifest: toml::Table = r#"
            [dev-dependencies]
            persia = { path = ".", features = ["test-hooks"] }
            [dependencies]
            other = { path = "." }
            [target.'cfg(unix)'.dev-dependencies]
            persia = { path = ".", version = "=0.0.0" }
        "#
        .parse()
        .unwrap();
        // Only the crate itself, only as a dev-dependency, only by `path = "."` and with no version.
        assert_eq!(
            not_inherited("persia", &manifest),
            [
                "persia -> other ([dependencies]): must be `other.workspace = true`",
                "persia -> persia ([target.'cfg(unix)'.dev-dependencies]): must be `persia.workspace = true`",
            ]
        );
        assert_eq!(
            not_inherited("persia-cli", &manifest)
                .iter()
                .filter(|e| e.starts_with("persia-cli -> persia "))
                .count(),
            2
        );
    }
}
