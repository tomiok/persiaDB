//! The `cargo binstall` metadata of the two binaries (ROADMAP 10.5.5): `[package.metadata.binstall]` in
//! `crates/persia-cli/Cargo.toml` and `crates/persia-server/Cargo.toml` names, for each target `scripts/dist.sh`
//! builds, the archive of a release and the binary's path inside it, as the script writes them.
//!
//! - **What is held.** For every target of `TARGETS` in `scripts/dist.sh`, the table with its override for that target
//!   renders an address in the repository's Release of the workspace's version whose last name is one that
//!   `scripts/dist.sh names` prints, in the format of its suffix, and a `bin-dir` that is the archive's directory and
//!   the binary of `BINS`, with `.exe` on Windows. Any other target has no archive: binstall then builds from
//!   source, and `quick-install` (a third party's builds) stays off.
//! - **What it does not hold.** That the Release has the files: CI's `binstall` job resolves every target against
//!   the Release of the workspace's version with binstall itself, and installs `persia` that way on Linux, macOS and
//!   Windows.

use super::dist::{bash_array, workspace_version};
use super::guides::read;

/// The fields of one `[package.metadata.binstall]` table, or of one of its `overrides`.
fn fields(table: &toml::Table) -> Vec<(&str, &str)> {
    ["pkg-url", "bin-dir", "pkg-fmt"]
        .into_iter()
        .filter_map(|key| Some((key, table.get(key)?.as_str()?)))
        .collect()
}

/// `template` with binstall's variables in their `{ name }` form replaced; `None` when a brace is left over.
fn render(template: &str, values: &[(&str, &str)]) -> Option<String> {
    let mut text = template.to_owned();
    for (name, value) in values {
        text = text.replace(&format!("{{ {name} }}"), value);
    }
    (!text.contains('{') && !text.contains('}')).then_some(text)
}

/// What is wrong with the fields `merged` (the table with the target's override) for `target`.
fn target_problems(
    merged: &[(&str, &str)],
    target: &str,
    binary: &str,
    version: &str,
    repository: &str,
    names: &[String],
) -> Vec<String> {
    let get = |key: &str| merged.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let exe = if target.contains("-windows-") {
        ".exe"
    } else {
        ""
    };
    let values = [
        ("repo", repository),
        ("version", version),
        ("target", target),
        ("bin", binary),
        ("binary-ext", exe),
    ];
    let release = format!("{repository}/releases/download/v{version}/");
    let Some(url) = get("pkg-url").and_then(|t| render(t, &values)) else {
        return vec![format!(
            "{target}: no pkg-url, or one with a variable the check does not know"
        )];
    };
    let Some(name) = url.strip_prefix(&release) else {
        return vec![format!(
            "{target}: {url} is not a file of the Release {release}"
        )];
    };
    if !names.iter().any(|n| n == name) {
        return vec![format!(
            "{target}: {name} is not an archive scripts/dist.sh writes"
        )];
    }
    let (stem, format) = if let Some(stem) = name.strip_suffix(".zip") {
        (stem, "zip")
    } else if let Some(stem) = name.strip_suffix(".tar.gz") {
        (stem, "tgz")
    } else {
        return vec![format!("{target}: {name} is neither a .tar.gz nor a .zip")];
    };
    let mut problems = Vec::new();
    if !name.starts_with(&format!("{binary}-v{version}-{target}.")) {
        problems.push(format!(
            "{target}: {name} is the archive of another binary or target"
        ));
    }
    if get("pkg-fmt") != Some(format) {
        problems.push(format!(
            "{target}: pkg-fmt is {:?}, and {name} is {format}",
            get("pkg-fmt")
        ));
    }
    let want = format!("{stem}/{binary}{exe}");
    let bin_dir = get("bin-dir").and_then(|t| render(t, &values));
    if bin_dir.as_deref() != Some(want.as_str()) {
        problems.push(format!(
            "{target}: bin-dir is {bin_dir:?}, and the archive holds {want}"
        ));
    }
    problems
}

/// What is wrong with the binstall table of `manifest`, the manifest of the package that builds `binary`: for each
/// target, the archive and path it renders against `names`, the archives of `version` that `scripts/dist.sh` writes.
fn binstall_problems(
    manifest: &toml::Table,
    binary: &str,
    targets: &[&str],
    version: &str,
    repository: &str,
    names: &[String],
) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(table) = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("binstall"))
        .and_then(toml::Value::as_table)
    else {
        return vec!["no [package.metadata.binstall]".to_owned()];
    };
    let keys: Vec<&str> = table.keys().map(String::as_str).collect();
    for key in &keys {
        if ![
            "pkg-url",
            "bin-dir",
            "pkg-fmt",
            "disabled-strategies",
            "overrides",
        ]
        .contains(key)
        {
            problems.push(format!("`{key}`: a key the check does not know"));
        }
    }
    let disabled: Vec<&str> = table
        .get("disabled-strategies")
        .and_then(toml::Value::as_array)
        .map(|a| a.iter().filter_map(toml::Value::as_str).collect())
        .unwrap_or_default();
    if disabled != ["quick-install"] {
        problems.push(format!(
            "disabled-strategies is {disabled:?}, not [\"quick-install\"]: a target without an archive builds from source"
        ));
    }
    let overrides = table
        .get("overrides")
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default();
    for target in overrides.keys() {
        if !targets.contains(&target.as_str()) {
            problems.push(format!(
                "an override for {target}, which scripts/dist.sh does not build"
            ));
        }
    }
    let base = fields(table);
    for target in targets {
        let mut merged = base.clone();
        if let Some(over) = overrides.get(*target).and_then(toml::Value::as_table) {
            for key in over.keys() {
                if !["pkg-url", "bin-dir", "pkg-fmt"].contains(&key.as_str()) {
                    problems.push(format!(
                        "{target}: `{key}` in its override, a key the check does not know"
                    ));
                }
            }
            for (key, value) in fields(over) {
                merged.retain(|(k, _)| *k != key);
                merged.push((key, value));
            }
        }
        problems.extend(target_problems(
            &merged, target, binary, version, repository, names,
        ));
    }
    problems
}

/// The package that builds each binary (`BINS` of `scripts/dist.sh`), the targets, the version and the repository.
fn inputs() -> (Vec<(String, String)>, Vec<String>, String, String) {
    let dist = read("scripts/dist.sh");
    let bins = bash_array(&dist, "BINS")
        .into_iter()
        .map(|entry| {
            let (binary, package) = entry.split_once(':').expect("BINS: `<binary>:<package>`");
            (binary.to_owned(), package.to_owned())
        })
        .collect();
    let targets = bash_array(&dist, "TARGETS")
        .into_iter()
        .map(str::to_owned)
        .collect();
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let repository = manifest["workspace"]["package"]["repository"]
        .as_str()
        .unwrap()
        .to_owned();
    (bins, targets, workspace_version(), repository)
}

#[cfg(unix)]
#[test]
fn the_binstall_metadata_names_the_archives_dist_sh_writes() {
    let (bins, targets, version, repository) = inputs();
    let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
    let names = super::dist::listed("names");
    assert_eq!(bins.len(), 2);
    // The path inside an archive the tables name, `<stem>/<binary><.exe on Windows>`, is the one dist.sh packs and
    // then runs from the unpacked copy.
    let dist = read("scripts/dist.sh");
    for line in [
        "cp \"$exe\" LICENSE NOTICE \"$out/$stem/\"",
        "printed=\"$(\"$out/$stem.check/$stem/$bin$suffix\" --version | tr -d '\\r')\" \\",
    ] {
        assert!(
            dist.lines().any(|l| l.trim() == line),
            "scripts/dist.sh no longer has `{line}`: the binstall tables name that layout"
        );
    }
    for (binary, package) in &bins {
        let manifest: toml::Table = read(&format!("crates/{package}/Cargo.toml"))
            .parse()
            .unwrap();
        // The binary the package builds is the one the archive holds.
        let built = manifest
            .get("bin")
            .and_then(toml::Value::as_array)
            .and_then(|b| b.first())
            .and_then(|b| b.get("name"))
            .and_then(toml::Value::as_str)
            .unwrap_or(package);
        assert_eq!(
            built, binary,
            "crates/{package}: its binary is not {binary}"
        );
        assert_eq!(
            binstall_problems(&manifest, binary, &targets, &version, &repository, &names),
            Vec::<String>::new(),
            "crates/{package}/Cargo.toml"
        );
    }
}

/// Tables that name another file, another path, another format, a target that is not built, or that leave the
/// third party's builds on, each fail.
#[test]
fn a_table_that_does_not_match_the_archives_fails() {
    let targets = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"];
    let repository = "https://github.com/o/r";
    let names: Vec<String> = [
        "persia-v1.2.3-x86_64-unknown-linux-gnu.tar.gz",
        "persia-v1.2.3-x86_64-pc-windows-msvc.zip",
        "persia-server-v1.2.3-x86_64-unknown-linux-gnu.tar.gz",
        "persia-server-v1.2.3-x86_64-pc-windows-msvc.zip",
    ]
    .map(str::to_owned)
    .to_vec();
    let good = "[package.metadata.binstall]\n\
        pkg-url = \"{ repo }/releases/download/v{ version }/persia-v{ version }-{ target }.tar.gz\"\n\
        bin-dir = \"persia-v{ version }-{ target }/{ bin }{ binary-ext }\"\n\
        pkg-fmt = \"tgz\"\n\
        disabled-strategies = [\"quick-install\"]\n\n\
        [package.metadata.binstall.overrides.x86_64-pc-windows-msvc]\n\
        pkg-url = \"{ repo }/releases/download/v{ version }/persia-v{ version }-{ target }.zip\"\n\
        pkg-fmt = \"zip\"\n";
    let problems = |text: &str, binary: &str| {
        let manifest: toml::Table = text.parse().unwrap();
        binstall_problems(&manifest, binary, &targets, "1.2.3", repository, &names)
    };
    assert_eq!(problems(good, "persia"), Vec::<String>::new());
    for (bad, needle) in [
        (
            good.replace(
                "persia-v{ version }-{ target }.zip",
                "persia-{ target }.zip",
            ),
            "is not an archive",
        ),
        (
            good.replace(
                "[package.metadata.binstall.overrides.x86_64-pc-windows-msvc]\n",
                "[package.metadata.binstall.overrides.aarch64-pc-windows-msvc]\n",
            ),
            "does not build",
        ),
        (
            good.replace("pkg-fmt = \"zip\"\n", ""),
            "pkg-fmt is Some(\"tgz\")",
        ),
        (
            good.replace("/{ bin }{ binary-ext }", "/{ bin }"),
            "bin-dir is Some(\"persia-v1.2.3-x86_64-pc-windows-msvc/persia\")",
        ),
        (
            good.replace("bin-dir = \"persia-v", "bin-dir = \"bin/persia-v"),
            "bin-dir is",
        ),
        (
            good.replace("disabled-strategies = [\"quick-install\"]\n", ""),
            "disabled-strategies",
        ),
        (
            good.replace(
                "/releases/download/v{ version }/",
                "/releases/latest/download/",
            ),
            "is not a file of the Release",
        ),
        (
            good.replace("{ target }.tar.gz", "{ target-family }.tar.gz"),
            "a variable the check does not know",
        ),
        (
            good.replace("pkg-fmt = \"tgz\"\n", "pkg-fmt = \"tgz\"\nsigning = 1\n"),
            "a key the check does not know",
        ),
        (
            good.replace(
                "pkg-fmt = \"zip\"\n",
                "pkg-fmt = \"zip\"\ndisabled-strategies = []\n",
            ),
            "`disabled-strategies` in its override",
        ),
        (
            "[package]\nname = \"x\"\n".to_owned(),
            "no [package.metadata.binstall]",
        ),
    ] {
        let found = problems(&bad, "persia");
        assert!(
            found.iter().any(|p| p.contains(needle)),
            "{needle}: {found:?}\n{bad}"
        );
    }
    // The table of one binary does not pass for the other.
    let found = problems(good, "persia-server");
    assert!(
        found
            .iter()
            .any(|p| p.contains("the archive of another binary")),
        "{found:?}"
    );
}

/// The docs say what binstall does not check: the tables have no `signing` section, so neither the release's
/// Sigstore signatures nor `SHA256SUMS`.
#[test]
fn the_docs_say_binstall_checks_no_signature() {
    let releasing = read("docs/releasing.md");
    let words = releasing.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("`cargo binstall` checks neither the signatures nor `SHA256SUMS`"),
        "docs/releasing.md does not say what cargo binstall leaves unchecked"
    );
    let readme = read("README.md");
    assert!(
        readme.contains("cargo binstall persia-cli"),
        "README.md does not name `cargo binstall persia-cli`"
    );
}
