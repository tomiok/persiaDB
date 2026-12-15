//! The PowerShell of the repository's PowerShell scripts (ROADMAP 10.5.7): `scripts/powershell.sh`, which pins
//! PowerShell and `PSScriptAnalyzer`, lints `scripts/*.ps1` with them, and gives the tests of `scripts/install.ps1`
//! (`install_ps1.rs`) their `pwsh`.
//!
//! - **Where it runs.** CI's lint job and the justfile's `lint` recipe, which `just check` runs, each call the script
//!   with no argument; `install_ps1.rs` calls it with `tool`.
//! - **The tools.** PowerShell is a download the script pins, one version and for each of four machines an archive
//!   and its SHA-256; `PSScriptAnalyzer` one package and its SHA-256. A download that is not the pinned file is refused
//!   and leaves nothing behind.
//! - **What fails.** A finding of any severity, and an analyzer that passes a script with an `Invoke-Expression`
//!   added: the script's own run shows both, in CI and in `just check`, on the real tools.

use super::dist::{bash_array, code, jobs};
use super::guides::read;
#[cfg(unix)]
use super::lint::executable;

const SCRIPT: &str = "scripts/powershell.sh";

/// The machines PowerShell is pinned for, as `uname -sm` prints them, with the part of each archive's name.
const MACHINES: [(&str, &str); 4] = [
    ("Linux x86_64", "linux-x64"),
    ("Linux aarch64", "linux-arm64"),
    ("Darwin arm64", "osx-arm64"),
    ("Darwin x86_64", "osx-x64"),
];

/// The value of the script's constant `name=<value>`, written once at the start of a line.
fn constant<'a>(script: &'a str, name: &str) -> &'a str {
    let prefix = format!("{name}=");
    let values: Vec<&str> = script
        .lines()
        .filter_map(|l| l.strip_prefix(&prefix))
        .collect();
    assert_eq!(values.len(), 1, "{SCRIPT}: one `{name}=` line");
    code(values[0]).trim()
}

fn is_sha256(sum: &str) -> bool {
    sum.len() == 64 && sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[test]
fn powershell_and_psscriptanalyzer_are_pinned_by_version_and_sha256() {
    let script = read(SCRIPT);
    for name in ["PWSH_VERSION", "PSSA_VERSION"] {
        let version = constant(&script, name);
        assert!(
            super::stability::is_version(version),
            "{SCRIPT}: {name} {version}"
        );
    }
    let entries: Vec<(String, String, String)> = bash_array(&script, "PWSH_ARCHIVES")
        .into_iter()
        .map(|entry| {
            let fields: Vec<&str> = entry
                .strip_prefix('\'')
                .and_then(|e| e.strip_suffix('\''))
                .unwrap_or_else(|| panic!("{SCRIPT}: `{entry}` is not in single quotes"))
                .split('|')
                .collect();
            assert_eq!(fields.len(), 3, "{SCRIPT}: `{entry}`");
            (
                fields[0].to_owned(),
                fields[1].to_owned(),
                fields[2].to_owned(),
            )
        })
        .collect();
    assert_eq!(
        entries
            .iter()
            .map(|e| (e.0.as_str(), e.1.as_str()))
            .collect::<Vec<_>>(),
        MACHINES,
        "{SCRIPT}: the machines of PWSH_ARCHIVES and the part of each archive's name"
    );
    let mut sums = std::collections::BTreeSet::new();
    for (machine, _, sum) in &entries {
        assert!(
            is_sha256(sum),
            "{SCRIPT}: {machine}: `{sum}` is not a SHA-256"
        );
        assert!(
            sums.insert(sum.as_str()),
            "{SCRIPT}: the SHA-256 {sum} twice"
        );
    }
    let pssa = constant(&script, "PSSA_SHA256");
    assert!(is_sha256(pssa), "{SCRIPT}: PSSA_SHA256 `{pssa}`");
    assert!(!sums.contains(pssa));
    // The downloads are the tools' own releases, over HTTPS and nothing else, and each is checked before it is kept.
    for needle in [
        "download \"$archive\" \"https://github.com/PowerShell/PowerShell/releases/download/v$PWSH_VERSION/$archive\" \"$sum\"",
        "download \"$nupkg\" \"https://github.com/PowerShell/PSScriptAnalyzer/releases/download/$PSSA_VERSION/$nupkg\" \\",
        "archive=\"powershell-$PWSH_VERSION-$part.tar.gz\"",
        "nupkg=\"PSScriptAnalyzer.$PSSA_VERSION.nupkg\"",
        "if ! curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o \"$part\" \"$url\"; then",
        "if ! matches \"$part\" \"$sum\"; then",
        "if [ \"$said\" != \"PowerShell $PWSH_VERSION\" ]; then",
        "if [ \"$said\" != \"$PSSA_VERSION\" ]; then",
        "Invoke-ScriptAnalyzer -Path $file -Settings @{} -Severity Information, Warning, Error, ParseError",
        "export POWERSHELL_TELEMETRY_OPTOUT=1",
        "stamp=\"$sum $PSSA_SHA256\"",
        "*PSAvoidUsingInvokeExpression*) ;;",
    ] {
        assert!(script.contains(needle), "{SCRIPT}: no `{needle}`");
    }
}

#[test]
fn ci_s_lint_job_and_just_check_run_the_script() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    let (_, lint) = all
        .iter()
        .find(|(name, _)| *name == "lint")
        .expect("ci.yml: the job `lint`");
    assert!(
        lint.iter()
            .any(|l| l.trim() == "- run: bash scripts/powershell.sh"),
        "ci.yml: the lint job does not run `bash scripts/powershell.sh`"
    );
    let justfile = read("justfile");
    let recipe: Vec<&str> = justfile
        .lines()
        .skip_while(|l| *l != "lint:")
        .skip(1)
        .take_while(|l| l.starts_with("    "))
        .map(str::trim)
        .collect();
    assert!(
        recipe.contains(&"bash scripts/powershell.sh"),
        "justfile: the recipe `lint` does not run `bash scripts/powershell.sh`: {recipe:?}"
    );
    assert!(
        read("CONTRIBUTING.md").contains("bash scripts/powershell.sh"),
        "CONTRIBUTING.md does not name `bash scripts/powershell.sh`"
    );
}

/// A `curl` for the test, which downloads nothing: it takes the script's call, writes the address to
/// `$FAKE_SERVED/log`, and answers with bytes that are not the pinned file.
#[cfg(unix)]
const FAKE_CURL: &str = r#"#!/bin/sh
[ "$#" = 9 ] && [ "$1" = --proto ] && [ "$2" = =https ] && [ "$3" = --tlsv1.2 ] && [ "$4" = -fsSL ] \
    && [ "$5" = --retry ] && [ "$6" = 3 ] && [ "$7" = -o ] || exit 64
echo "$9" >> "$FAKE_SERVED/log"
echo "not the pinned file" > "$8"
"#;

/// A download that is not the pinned file is refused, and nothing is left under the tools directory.
#[cfg(unix)]
#[test]
fn a_download_that_is_not_the_pinned_file_is_refused_and_nothing_is_kept() {
    let uname = std::process::Command::new("uname")
        .arg("-sm")
        .output()
        .unwrap();
    let machine = String::from_utf8(uname.stdout).unwrap().trim().to_owned();
    let Some((_, part)) = MACHINES.iter().find(|(m, _)| *m == machine) else {
        return;
    };
    let root = std::env::temp_dir().join(format!("persia-xtask-powershell-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).unwrap();
    }
    std::fs::create_dir_all(root.join("served")).unwrap();
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::write(root.join(SCRIPT), read(SCRIPT)).unwrap();
    executable(&root.join("bin/curl"), FAKE_CURL);
    let script = read(SCRIPT);
    let version = constant(&script, "PWSH_VERSION");
    for command in [&[][..], &["tool"], &["lint"]] {
        let out = std::process::Command::new("bash")
            .arg(root.join(SCRIPT))
            .args(command)
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    root.join("bin").display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("FAKE_SERVED", root.join("served"))
            .env_remove("LINT_TOOLS")
            .output()
            .unwrap();
        let url = format!(
            "https://github.com/PowerShell/PowerShell/releases/download/v{version}/powershell-{version}-{part}.tar.gz"
        );
        assert_eq!(out.status.code(), Some(1), "{command:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            format!(
                "powershell: {url} is not the file with SHA-256 {}\n",
                bash_array(&script, "PWSH_ARCHIVES")
                    .iter()
                    .find(|e| e.contains(&format!("|{part}|")))
                    .unwrap()
                    .trim_matches('\'')
                    .rsplit('|')
                    .next()
                    .unwrap()
            ),
            "{command:?}"
        );
        let kept = std::fs::read_dir(root.join("target/tools"))
            .unwrap()
            .count();
        assert_eq!(kept, 0, "{command:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}
