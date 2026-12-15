//! The install script for Windows (ROADMAP 10.5.7): `scripts/install.ps1`, for Windows PowerShell 5.1 and
//! PowerShell 7, which installs `persia.exe` from the `.zip` of a GitHub Release after checking the release's
//! signature and the archive's checksum: the contract of `scripts/install.sh` (`install.rs`).
//!
//! - **What it downloads.** The archive of `scripts/dist.sh`'s Windows target, named as `dist.sh` names it, from the
//!   repository `Cargo.toml` names.
//! - **How it checks.** The signature of `SHA256SUMS` with the `cosign verify-blob` command `docs/releasing.md`
//!   gives, for the identity of the release workflow on the tag; then the archive against its line of `SHA256SUMS`,
//!   before anything is unpacked. Without cosign (or with one older than 3.1.3) it stops, unless told to go on
//!   without the signature.
//! - **What fails.** The tests run the script with the PowerShell `scripts/powershell.sh` pins, in a tree of its own,
//!   with stand-ins for the downloads (an `Invoke-WebRequest` that serves a release made here) and for cosign, and
//!   the variables a Windows machine sets (`OS`, `PROCESSOR_ARCHITECTURE`): a machine with no archive, an archive that
//!   does not match its checksum, a signature that does not verify, a binary that is not the version, and a missing
//!   cosign each install nothing and exit non-zero. They are `cfg(unix)`: the stand-ins are `sh` scripts, and the
//!   pinned PowerShell is Linux's and macOS's. CI's `install` job runs the script itself (with `-Version`, twice)
//!   against the newest Release on Windows, with Windows PowerShell 5.1, and its reading of the list of releases on
//!   a real answer.

use super::dist::{bash_array, jobs};
use super::guides::read;

const SCRIPT: &str = "scripts/install.ps1";

/// How the script reads GitHub's list of releases, the same in CI's `install` job, which runs it in Windows
/// PowerShell 5.1 on a real answer.
const PARSE: &str =
    "@(Get-Content -Raw -LiteralPath $list | ConvertFrom-Json | ForEach-Object { $_ })";

/// The value of the script's variable `$name = '<value>'`, assigned once at the start of a line.
fn constant<'a>(script: &'a str, name: &str) -> &'a str {
    let prefix = format!("${name} = '");
    let values: Vec<&str> = script
        .lines()
        .filter_map(|l| l.strip_prefix(&prefix))
        .collect();
    assert_eq!(values.len(), 1, "{SCRIPT}: one `${name} = '...'` line");
    values[0]
        .strip_suffix('\'')
        .unwrap_or_else(|| panic!("{SCRIPT}: `${name}` is not one quoted string"))
}

/// Windows PowerShell 5.1 reads a script without a byte-order mark in the machine's ANSI code page: the script is
/// ASCII, so every code page reads it alike. It says which PowerShell it needs, and it stops on the first error.
#[test]
fn the_script_is_ascii_for_windows_powershell() {
    let script = read(SCRIPT);
    assert!(script.is_ascii(), "{SCRIPT}: a character that is not ASCII");
    assert!(!script.contains('\r'), "{SCRIPT}: a carriage return");
    for line in [
        "#Requires -Version 5.1",
        "Set-StrictMode -Version 3.0",
        "$ErrorActionPreference = 'Stop'",
    ] {
        assert!(
            script.lines().any(|l| l == line),
            "{SCRIPT}: no line `{line}`"
        );
    }
}

/// It downloads from the repository the workspace names, the archive of `scripts/dist.sh`'s Windows target, and
/// checks the signature with the command `docs/releasing.md` gives a user, for the identity `scripts/dist.sh` signs
/// as on a tag.
#[test]
fn the_script_checks_the_signature_with_the_documented_command() {
    let script = read(SCRIPT);
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let repository = manifest["workspace"]["package"]["repository"]
        .as_str()
        .unwrap();
    assert_eq!(constant(&script, "Repository"), repository);
    let dist = read("scripts/dist.sh");
    let issuer = dist
        .lines()
        .find_map(|l| l.strip_prefix("ISSUER="))
        .expect("scripts/dist.sh: ISSUER=");
    assert_eq!(constant(&script, "Issuer"), issuer);
    assert_eq!(
        constant(&script, "Api"),
        repository.replace("https://github.com/", "https://api.github.com/repos/") + "/releases"
    );
    let windows: Vec<&str> = bash_array(&dist, "TARGETS")
        .into_iter()
        .filter(|t| t.contains("-windows-"))
        .collect();
    assert_eq!(
        windows,
        [constant(&script, "Target")],
        "scripts/dist.sh builds other Windows targets than {SCRIPT} knows"
    );
    assert!(
        dist.contains("*-windows-*) echo .zip ;;"),
        "scripts/dist.sh no longer packs Windows as a .zip"
    );
    let lines: Vec<&str> = script.lines().map(str::trim).collect();
    for line in [
        "$identity = \"$Repository/.github/workflows/release.yml@refs/tags/$tag\"",
        "$ran = Invoke-Program $cosign.Source @('verify-blob', 'SHA256SUMS', '--bundle', 'SHA256SUMS.sigstore.json',",
        "'--certificate-identity', $identity, '--certificate-oidc-issuer', $Issuer)",
        "$archive = \"$stem.zip\"",
        "$stem = \"persia-$tag-$Target\"",
        "Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $File",
    ] {
        assert!(lines.contains(&line), "{SCRIPT}: no line `{line}`");
    }
    assert!(
        script.contains(&format!("$releases = {PARSE}")),
        "{SCRIPT}: no `$releases = {PARSE}`"
    );
    let releasing = read("docs/releasing.md");
    let documented = format!(
        "cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \\\n     \
         --certificate-identity {repository}/.github/workflows/release.yml@refs/tags/vX.Y.Z \\\n     \
         --certificate-oidc-issuer {issuer}"
    );
    assert!(
        releasing.contains(&documented),
        "docs/releasing.md no longer gives the command {SCRIPT} runs:\n{documented}"
    );
}

/// CI's `install` job runs it on Windows with Windows PowerShell 5.1 and a cosign pinned like `scripts/dist.sh`'s
/// (its version, from the same release), and the pages that give `install.sh` give it too.
#[test]
fn ci_s_install_job_runs_the_script_on_windows_and_the_pages_name_it() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    let (_, job) = all
        .iter()
        .find(|(name, _)| *name == "install")
        .expect("ci.yml: the job `install`");
    let text = job.join("\n");
    let dist = read("scripts/dist.sh");
    let version = dist
        .lines()
        .find_map(|l| l.strip_prefix("COSIGN_VERSION="))
        .expect("scripts/dist.sh: COSIGN_VERSION=");
    for needle in [
        "os: [ubuntu-latest, macos-latest, windows-latest]",
        "powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 -Version \"$tag\" -To \"$RUNNER_TEMP\\bin\"",
        &format!(
            "https://github.com/sigstore/cosign/releases/download/v{version}/cosign-windows-amd64.exe"
        ),
        // A second run over the binary installed, which leaves it alone in the directory.
        "test \"$(ls -A \"$temp/bin\")\" = persia.exe",
        // The script's reading of the newest Release, in Windows PowerShell 5.1.
        PARSE,
    ] {
        assert!(
            text.contains(needle),
            "ci.yml: the install job lacks `{needle}`"
        );
    }
    // Windows sets `OS=Windows_NT`, which the script reads: a step's `OS` variable would hide it (it did, once).
    assert!(
        !text.contains("OS: ${{ runner.os }}"),
        "ci.yml: the install job sets `OS`, which hides Windows' own from {SCRIPT}"
    );
    for page in [
        "README.md",
        "website/src/content/docs/guide/getting-started.md",
        "docs/releasing.md",
    ] {
        assert!(
            read(page).contains(
                "https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.ps1"
            ),
            "{page} does not give the address of {SCRIPT}"
        );
    }
}

#[cfg(unix)]
mod behavior {
    use super::super::dist::workspace_version;
    use super::super::guides::{read, root};
    use super::super::install::{FAKE_COSIGN, REAL_ANSWER, cosign_installed};
    use super::super::lint::{executable, sha256};
    use super::SCRIPT;
    use std::path::{Path, PathBuf};

    /// The PowerShell `scripts/powershell.sh tool` pins (downloaded and unpacked once into `target/tools`, checked
    /// again on each run), once for all the tests of the run. `None` where it cannot be had (offline, say), or where
    /// `zip` is not installed (the tests pack their archives with it), which skips the tests with a message, unless
    /// `CI` is set: there it is a failure.
    fn pwsh() -> Option<PathBuf> {
        static PWSH: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
        let got = PWSH.get_or_init(|| {
            let zip = std::process::Command::new("zip").arg("-v").output();
            if !zip.is_ok_and(|out| out.status.success()) {
                return Err(
                    "zip is not installed: the tests pack their archives with it".to_owned(),
                );
            }
            let out = std::process::Command::new("bash")
                .arg(root().join("scripts/powershell.sh"))
                .arg("tool")
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned());
            }
            let path = String::from_utf8(out.stdout).map_err(|e| e.to_string())?;
            Ok(root().join(path.trim()))
        });
        match got {
            Ok(path) => Some(path.clone()),
            Err(why) if std::env::var_os("CI").is_some() => {
                panic!("scripts/powershell.sh tool failed, and CI runs these tests: {why}")
            }
            Err(why) => {
                eprintln!(
                    "skipped: the tests of {SCRIPT} need the pinned PowerShell, which `bash scripts/powershell.sh \
                     tool` could not give: {why}"
                );
                None
            }
        }
    }

    /// What the tests run: the stand-in for the downloads, then `FAKE_CALL`, the call of the script with the tests'
    /// arguments. `Invoke-WebRequest` is a function here, which the script's calls find before the command of that name:
    /// it takes the script's form of call, writes the address to `$FAKE_SERVED/log`, and copies the file at the
    /// address's path (without `https://`) under `$FAKE_SERVED`, or fails as a 404 does when there is none.
    const DRIVER: &str = r#"
$PSStyle.OutputRendering = 'PlainText'
$ErrorActionPreference = 'Stop'
function Invoke-WebRequest {
    param([switch] $UseBasicParsing, [string] $Uri, [string] $OutFile)
    Add-Content -LiteralPath (Join-Path $env:FAKE_SERVED 'log') -Value $Uri
    if (-not $UseBasicParsing -or -not $OutFile -or -not $Uri.StartsWith('https://')) {
        throw "not the script's call: $Uri"
    }
    $file = Join-Path $env:FAKE_SERVED $Uri.Substring(8)
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) {
        throw 'Response status code does not indicate success: 404 (Not Found).'
    }
    Copy-Item -LiteralPath $file -Destination $OutFile
}
$global:LASTEXITCODE = 0
& ([scriptblock]::Create($env:FAKE_CALL))
exit $LASTEXITCODE
"#;

    /// A tree of its own for a copy of the script, with stand-ins for what it reaches outside: `cosign/` holds a
    /// cosign, and `served/` a Release of `version` as GitHub would serve it (the `.zip` of Windows, whose
    /// `persia.exe` prints `persia <version>`, `SHA256SUMS`, and a bundle signed for the tag) and the API's answer
    /// naming it as the newest release.
    struct Tree {
        root: PathBuf,
        pwsh: PathBuf,
        version: String,
    }

    impl Tree {
        fn new(test: &str) -> Option<Self> {
            use std::fmt::Write as _;
            let pwsh = pwsh()?;
            let root = std::env::temp_dir().join(format!(
                "persia-xtask-install-ps1-{test}-{}",
                std::process::id()
            ));
            if root.exists() {
                std::fs::remove_dir_all(&root).unwrap();
            }
            std::fs::create_dir_all(root.join("tmp")).unwrap();
            std::fs::create_dir_all(root.join("bin")).unwrap();
            std::fs::create_dir_all(root.join("scripts")).unwrap();
            std::fs::write(root.join(SCRIPT), read(SCRIPT)).unwrap();
            executable(&root.join("cosign/cosign"), FAKE_COSIGN);
            let tree = Self {
                root,
                pwsh,
                version: workspace_version(),
            };
            std::fs::create_dir_all(tree.release()).unwrap();
            let archive = tree.archive(&format!("persia {}", tree.version));
            let mut sums = String::new();
            // The other targets' archives are listed as in a real release, and never downloaded.
            for target in ["x86_64-unknown-linux-gnu", "aarch64-apple-darwin"] {
                writeln!(
                    sums,
                    "{}  persia-v{}-{target}.tar.gz",
                    "1".repeat(64),
                    tree.version
                )
                .unwrap();
            }
            writeln!(
                sums,
                "{}  {archive}",
                sha256(&tree.release().join(&archive))
            )
            .unwrap();
            tree.sums(&sums);
            tree.api(&format!(
                "[\n  {{\n    \"url\": \"x\",\n    \"tag_name\": \"v{}\",\n    \"body\": \"Not \\\"tag_name\\\": \\\"v9.9.9\\\", a decoy.\"\n  }}\n]\n",
                tree.version
            ));
            Some(tree)
        }

        /// The directory of the release's files.
        fn release(&self) -> PathBuf {
            self.root.join(format!(
                "served/github.com/tomiok/persiaDB/releases/download/v{}",
                self.version
            ))
        }

        /// The archive's name.
        fn name(&self) -> String {
            format!("persia-v{}-x86_64-pc-windows-msvc.zip", self.version)
        }

        /// Writes the archive into the release, with a `persia.exe` that prints `says`, and returns its name. Packed
        /// with `zip`, which keeps the mode that lets the stand-in run (PowerShell's own `Compress-Archive` does not).
        fn archive(&self, says: &str) -> String {
            let stem = format!("persia-v{}-x86_64-pc-windows-msvc", self.version);
            let staging = self.root.join("staging");
            if staging.exists() {
                std::fs::remove_dir_all(&staging).unwrap();
            }
            executable(
                &staging.join(&stem).join("persia.exe"),
                &format!("#!/bin/sh\necho '{says}'\n"),
            );
            std::fs::write(staging.join(&stem).join("LICENSE"), "license\n").unwrap();
            let archive = self.name();
            let file = self.release().join(&archive);
            std::fs::remove_file(&file).ok();
            let zip = std::process::Command::new("zip")
                .arg("-qr")
                .arg(&file)
                .arg(&stem)
                .current_dir(&staging)
                .status()
                .expect("the tests of scripts/install.ps1 pack their archives with `zip`");
            assert!(zip.success());
            archive
        }

        /// Writes `SHA256SUMS` and its bundle, signed for the release's tag.
        fn sums(&self, text: &str) {
            let file = self.release().join("SHA256SUMS");
            std::fs::write(&file, text).unwrap();
            let cksum = std::process::Command::new("sh")
                .arg("-c")
                .arg("cksum < \"$1\"")
                .arg("sh")
                .arg(&file)
                .output()
                .unwrap();
            let identity = format!(
                "https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v{}",
                self.version
            );
            std::fs::write(
                self.release().join("SHA256SUMS.sigstore.json"),
                format!(
                    "{}|{identity}\n",
                    String::from_utf8(cksum.stdout).unwrap().trim()
                ),
            )
            .unwrap();
        }

        /// Serves `text` as the API's list of releases.
        fn api(&self, text: &str) {
            let dir = self
                .root
                .join("served/api.github.com/repos/tomiok/persiaDB");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("releases?per_page=1"), text).unwrap();
        }

        /// Runs the script on a Windows of the architecture `arch` (`PROCESSOR_ARCHITECTURE`), with or without
        /// cosign on the PATH: its exit code, standard output and standard error. Each run starts with an empty log
        /// of the downloads and of cosign, and leaves no scratch directory.
        fn run(
            &self,
            arch: &str,
            cosign: bool,
            args: &[&str],
            env: &[(&str, &str)],
        ) -> (Option<i32>, String, String) {
            for log in ["log", "cosign"] {
                std::fs::remove_file(self.root.join("served").join(log)).ok();
            }
            let path = std::env::var("PATH").unwrap();
            let mut dirs = vec![self.root.join("bin").display().to_string()];
            if cosign {
                dirs.push(self.root.join("cosign").display().to_string());
            }
            dirs.push(path);
            // A parameter's name as it is, every other argument in single quotes (a quote in it doubled).
            let call = std::iter::once("& $env:FAKE_SCRIPT".to_owned())
                .chain(args.iter().map(|a| {
                    if a.strip_prefix('-')
                        .is_some_and(|n| !n.is_empty() && n.chars().all(char::is_alphabetic))
                    {
                        (*a).to_owned()
                    } else {
                        format!("'{}'", a.replace('\'', "''"))
                    }
                }))
                .collect::<Vec<_>>()
                .join(" ");
            let out = std::process::Command::new(&self.pwsh)
                .args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    DRIVER,
                ])
                .env("PATH", dirs.join(":"))
                .env("FAKE_SERVED", self.root.join("served"))
                .env("FAKE_SCRIPT", self.root.join(SCRIPT))
                .env("FAKE_CALL", call)
                .env("OS", "Windows_NT")
                .env("PROCESSOR_ARCHITECTURE", arch)
                .env_remove("PROCESSOR_ARCHITEW6432")
                .env("TMPDIR", self.root.join("tmp"))
                .env("HOME", self.root.join("home"))
                .env("POWERSHELL_TELEMETRY_OPTOUT", "1")
                .env_remove("PERSIA_INSTALL_DIR")
                .env_remove("PERSIA_NO_SIGNATURE")
                .envs(env.iter().copied())
                .current_dir(&self.root)
                .output()
                .unwrap();
            let left: Vec<_> = std::fs::read_dir(self.root.join("tmp"))
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert!(
                left.is_empty(),
                "a run of {SCRIPT} {args:?} left {left:?} in the temporary directory"
            );
            (
                out.status.code(),
                String::from_utf8(out.stdout).unwrap(),
                String::from_utf8(out.stderr).unwrap(),
            )
        }

        /// The addresses downloaded in the last run, or the identities cosign was asked about.
        fn said(&self, log: &str) -> Vec<String> {
            std::fs::read_to_string(self.root.join("served").join(log))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }

        /// The address of a file of the release.
        fn url(&self, name: &str) -> String {
            format!(
                "https://github.com/tomiok/persiaDB/releases/download/v{}/{name}",
                self.version
            )
        }

        /// The identity the release's bundle is signed for.
        fn identity(&self) -> String {
            format!(
                "https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v{}",
                self.version
            )
        }

        /// The names in the directory `dir`, sorted; none when there is no directory.
        fn names(dir: &Path) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .map(|d| {
                    d.map(|e| e.unwrap().file_name().into_string().unwrap())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                std::fs::remove_dir_all(&self.root).unwrap();
            }
        }
    }

    /// On an `x86_64` Windows the script downloads the archive, the checksum file and its signature, checks both, and
    /// installs `persia.exe` into the directory asked for; a second run replaces it. A 32-bit PowerShell on that
    /// Windows (which reads `x86` and has `PROCESSOR_ARCHITEW6432`) installs the same archive.
    #[test]
    fn the_archive_is_checked_and_installed() {
        let Some(tree) = Tree::new("install") else {
            return;
        };
        let to = tree.root.join("to");
        let to_arg = to.display().to_string();
        let version = tree.version.clone();
        for (arch, env) in [
            ("AMD64", &[][..]),
            ("x86", &[("PROCESSOR_ARCHITEW6432", "AMD64")][..]),
        ] {
            let (code, stdout, stderr) =
                tree.run(arch, true, &["-Version", &version, "-To", &to_arg], env);
            assert_eq!((code, stderr.as_str()), (Some(0), ""), "{arch}: {stdout}");
            assert_eq!(
                tree.said("log"),
                [
                    tree.url(&tree.name()),
                    tree.url("SHA256SUMS"),
                    tree.url("SHA256SUMS.sigstore.json")
                ],
                "{arch}"
            );
            assert_eq!(tree.said("cosign"), [tree.identity()], "{arch}");
            let installed = to.join("persia.exe");
            assert_eq!(
                stdout,
                format!(
                    "install.ps1: persia {version} for x86_64-pc-windows-msvc, from \
                     https://github.com/tomiok/persiaDB/releases/download/v{version}\n\
                     install.ps1: SHA256SUMS is signed by {}\n\
                     install.ps1: {} matches SHA256SUMS\n\
                     install.ps1: installed {} (persia {version})\n\
                     install.ps1: {to_arg} is not on your PATH: add it, or run {}\n",
                    tree.identity(),
                    tree.name(),
                    installed.display(),
                    installed.display(),
                ),
                "{arch}"
            );
            assert_eq!(Tree::names(&to), ["persia.exe"], "{arch}");
            let ran = std::process::Command::new(&installed).output().unwrap();
            assert_eq!(
                String::from_utf8(ran.stdout).unwrap(),
                format!("persia {version}\n")
            );
        }
        // A `v` before the version is allowed; a directory on the PATH is not pointed out.
        let path = format!("{}:{}", to.display(), std::env::var("PATH").unwrap());
        let (code, stdout, stderr) = tree.run(
            "AMD64",
            true,
            &[
                "-Version",
                &format!("v{version}"),
                "-To",
                &format!("{to_arg}/"),
            ],
            &[(
                "PATH",
                &format!("{}:{path}", tree.root.join("cosign").display()),
            )],
        );
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        assert!(!stdout.contains("not on your PATH"), "{stdout}");
    }

    /// The defaults: the newest Release of the API's list (its first, a pre-release included; a field-like text in
    /// its notes is not the field, and GitHub's real answer reads too), and `$env:PERSIA_INSTALL_DIR`, else
    /// `~/.local/bin`.
    #[test]
    fn the_defaults_are_the_newest_release_and_the_user_s_bin_directory() {
        let Some(tree) = Tree::new("defaults") else {
            return;
        };
        let api = "https://api.github.com/repos/tomiok/persiaDB/releases?per_page=1".to_owned();
        let (code, stdout, stderr) = tree.run("AMD64", true, &[], &[]);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        assert_eq!(tree.said("log")[..2], [api.clone(), tree.url(&tree.name())]);
        let home = tree.root.join("home/.local/bin");
        assert_eq!(Tree::names(&home), ["persia.exe"]);
        let chosen = tree.root.join("chosen");
        tree.api(&REAL_ANSWER.replace("@VERSION@", &tree.version));
        let (code, stdout, stderr) = tree.run(
            "AMD64",
            true,
            &[],
            &[("PERSIA_INSTALL_DIR", &chosen.display().to_string())],
        );
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        assert_eq!(Tree::names(&chosen), ["persia.exe"]);
        // An answer that names no release, or no answer.
        for answer in [
            "[]\n",
            "{\"message\": \"Not Found\"}\n",
            "not json\n",
            "[{\"tag_name\": \"1.0.0\"}]\n",
        ] {
            tree.api(answer);
            let (code, stdout, stderr) = tree.run("AMD64", true, &[], &[]);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{answer}");
            assert_eq!(
                stderr,
                "install.ps1: https://api.github.com/repos/tomiok/persiaDB/releases names no release\n",
                "{answer}"
            );
            assert_eq!(tree.said("log"), std::slice::from_ref(&api), "{answer}");
        }
        std::fs::remove_file(
            tree.root
                .join("served/api.github.com/repos/tomiok/persiaDB/releases?per_page=1"),
        )
        .unwrap();
        let (code, _, stderr) = tree.run("AMD64", true, &[], &[]);
        assert_eq!(code, Some(1));
        assert_eq!(
            stderr,
            "install.ps1: could not ask GitHub for the newest release \
             (https://api.github.com/repos/tomiok/persiaDB/releases): name one with -Version X.Y.Z\n"
        );
    }

    /// An archive that does not match its line of `SHA256SUMS`, or that has none or two, installs nothing; nor does a
    /// `SHA256SUMS` rewritten to match a changed archive, whose signature no longer verifies, or a binary that is not
    /// the version asked for.
    #[test]
    fn an_archive_that_fails_its_checksum_or_signature_installs_nothing() {
        let Some(tree) = Tree::new("checksum") else {
            return;
        };
        let to = tree.root.join("to");
        let to_arg = to.display().to_string();
        let version = tree.version.clone();
        let args = ["-Version", version.as_str(), "-To", to_arg.as_str()];
        let name = tree.name();
        let original_sums = std::fs::read_to_string(tree.release().join("SHA256SUMS")).unwrap();
        let original_sum = sha256(&tree.release().join(&name));
        // The archive changed after it was listed.
        tree.archive(&format!("persia {version}"));
        let changed = {
            let file = tree.release().join(&name);
            let mut bytes = std::fs::read(&file).unwrap();
            bytes.extend_from_slice(b"changed");
            std::fs::write(&file, bytes).unwrap();
            sha256(&file)
        };
        let (code, stdout, stderr) = tree.run("AMD64", true, &args, &[]);
        assert_eq!(code, Some(1), "{stdout}");
        assert_eq!(
            stderr,
            format!(
                "install.ps1: {name} does not match SHA256SUMS (its SHA-256 is {changed}, the file lists \
                 {original_sum}): nothing is installed\n"
            )
        );
        assert!(!to.exists());
        // SHA256SUMS rewritten to match, but its signature is of the old one.
        let rewritten = original_sums.replace(&original_sum, &changed);
        std::fs::write(tree.release().join("SHA256SUMS"), &rewritten).unwrap();
        let (code, _, stderr) = tree.run("AMD64", true, &args, &[]);
        assert_eq!(code, Some(1));
        assert!(
            stderr.starts_with(&format!(
                "install.ps1: the signature of SHA256SUMS does not verify for {}, so nothing is installed: ",
                tree.identity()
            )) && stderr.contains("Error: none of the signatures verify"),
            "{stderr}"
        );
        assert!(!to.exists());
        // No line for the archive, and two lines for it, both signed.
        for (sums, said) in [
            (
                original_sums
                    .lines()
                    .filter(|l| !l.ends_with(&name))
                    .flat_map(|l| [l, "\n"])
                    .collect::<String>(),
                format!("install.ps1: SHA256SUMS of v{version} has no line for {name}\n"),
            ),
            (
                format!("{rewritten}{changed}  {name}\n"),
                format!(
                    "install.ps1: SHA256SUMS of v{version} has more than one line for {name}\n"
                ),
            ),
            // A line for another name that ends with the archive's, and a line in capitals: neither is its line.
            (
                format!("{changed}  x{name}\n{}  {name}\n", changed.to_uppercase()),
                format!("install.ps1: SHA256SUMS of v{version} has no line for {name}\n"),
            ),
        ] {
            tree.sums(&sums);
            let (code, _, stderr) = tree.run("AMD64", true, &args, &[]);
            assert_eq!((code, stderr.as_str()), (Some(1), said.as_str()));
            assert!(!to.exists());
        }
        // A binary that does not print the version asked for.
        let archive = tree.archive("persia 0.0.1");
        tree.sums(&format!(
            "{}  {archive}\n",
            sha256(&tree.release().join(&archive))
        ));
        let (code, _, stderr) = tree.run("AMD64", true, &args, &[]);
        assert_eq!(code, Some(1));
        assert_eq!(
            stderr,
            format!(
                "install.ps1: persia-v{version}-x86_64-pc-windows-msvc/persia.exe --version printed `persia 0.0.1`, \
                 not `persia {version}`\n"
            )
        );
        assert!(!to.exists());
        // No archive in the release.
        std::fs::remove_file(tree.release().join(&archive)).unwrap();
        let (code, _, stderr) = tree.run("AMD64", true, &args, &[]);
        assert_eq!(code, Some(1));
        assert!(
            stderr.starts_with(&format!(
                "install.ps1: could not download {}: ",
                tree.url(&archive)
            )),
            "{stderr}"
        );
        assert!(!to.exists());
    }

    /// Without cosign it stops before downloading anything, unless `-NoSignature` or `PERSIA_NO_SIGNATURE` tells it
    /// to go on with the checksum alone, which it then says; `PERSIA_NO_SIGNATURE=0` does not.
    #[test]
    fn without_cosign_it_installs_only_when_told_to() {
        let Some(tree) = Tree::new("nocosign") else {
            return;
        };
        if cosign_installed() {
            eprintln!("skipped: a cosign on this machine's PATH would be found");
            return;
        }
        let to = tree.root.join("to");
        let to_arg = to.display().to_string();
        let version = tree.version.clone();
        let args = ["-Version", version.as_str(), "-To", to_arg.as_str()];
        for env in [&[][..], &[("PERSIA_NO_SIGNATURE", "0")][..]] {
            let (code, stdout, stderr) = tree.run("AMD64", false, &args, env);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{env:?}");
            assert_eq!(
                stderr,
                "install.ps1: cosign is not installed, so the release's signature cannot be checked: install cosign \
                 (https://docs.sigstore.dev/cosign/system_config/installation/), or run again with -NoSignature to \
                 install with the checksum alone\n",
                "{env:?}"
            );
            assert_eq!(tree.said("log"), Vec::<String>::new(), "{env:?}");
        }
        let mut with_switch = args.to_vec();
        with_switch.push("-NoSignature");
        for (args, env) in [
            (with_switch.as_slice(), &[][..]),
            (&args[..], &[("PERSIA_NO_SIGNATURE", "1")][..]),
        ] {
            std::fs::remove_dir_all(&to).ok();
            let (code, stdout, stderr) = tree.run("AMD64", false, args, env);
            assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
            assert!(
                stdout.contains(
                    "install.ps1: the signature is not checked (-NoSignature): only the checksum vouches for the \
                     download\n"
                ),
                "{stdout}"
            );
            assert_eq!(
                tree.said("log"),
                [tree.url(&tree.name()), tree.url("SHA256SUMS")]
            );
            assert_eq!(Tree::names(&to), ["persia.exe"]);
        }
    }

    /// A cosign older than 3.1.3, or one whose version cannot be read, is not used, and nothing is downloaded;
    /// `-NoSignature` does not ask it. 3.1.3 and later, and a version without its `v`, are used.
    #[test]
    fn an_old_cosign_installs_nothing() {
        let Some(tree) = Tree::new("oldcosign") else {
            return;
        };
        let to = tree.root.join("to");
        let to_arg = to.display().to_string();
        let version = tree.version.clone();
        let args = ["-Version", version.as_str(), "-To", to_arg.as_str()];
        for (old, said) in [
            ("v3.1.2", "cosign 3.1.2 is older than"),
            ("v2.6.5", "cosign 2.6.5 is older than"),
            ("v3.0.9", "cosign 3.0.9 is older than"),
            ("unknown", "could not read the version of cosign"),
            ("v3.1", "could not read the version of cosign"),
        ] {
            let (code, stdout, stderr) =
                tree.run("AMD64", true, &args, &[("FAKE_COSIGN_VERSION", old)]);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{old}");
            assert!(
                stderr.starts_with(&format!("install.ps1: {said}")),
                "{old}: {stderr}"
            );
            assert_eq!(tree.said("log"), Vec::<String>::new(), "{old}");
            assert!(!to.exists(), "{old}");
        }
        let mut with_switch = args.to_vec();
        with_switch.push("-NoSignature");
        let (code, _, stderr) = tree.run(
            "AMD64",
            true,
            &with_switch,
            &[("FAKE_COSIGN_VERSION", "v1.0.0")],
        );
        assert_eq!((code, stderr.as_str()), (Some(0), ""));
        assert_eq!(tree.said("cosign"), Vec::<String>::new());
        for new in ["v3.1.3", "3.2.0", "v4.0.0", "v10.0.0-rc.1"] {
            std::fs::remove_dir_all(&to).ok();
            let (code, stdout, stderr) =
                tree.run("AMD64", true, &args, &[("FAKE_COSIGN_VERSION", new)]);
            assert_eq!((code, stderr.as_str()), (Some(0), ""), "{new}: {stdout}");
            assert_eq!(tree.said("cosign"), [tree.identity()], "{new}");
        }
    }

    /// A machine no archive is built for (64-bit Arm, 32-bit x86, a system that is not Windows) and an argument that
    /// is not the script's stop before any download.
    #[test]
    fn an_unknown_machine_or_argument_downloads_nothing() {
        let Some(tree) = Tree::new("machine") else {
            return;
        };
        let version = tree.version.clone();
        let args = ["-Version", version.as_str()];
        let source = "build from source with `cargo install persia-cli` (with --version X.Y.Z for a pre-release)";
        for (arch, env, said) in [
            (
                "ARM64",
                &[][..],
                format!("no archive is built for Windows on the architecture ARM64: {source}"),
            ),
            (
                "x86",
                &[][..],
                format!("no archive is built for Windows on the architecture x86: {source}"),
            ),
            (
                "AMD64",
                &[("PROCESSOR_ARCHITEW6432", "ARM64")][..],
                format!("no archive is built for Windows on the architecture ARM64: {source}"),
            ),
            (
                "AMD64",
                &[("OS", "")][..],
                format!(
                    "this script installs the .zip of Windows: on Linux and macOS, run scripts/install.sh; \
                     elsewhere, {source}"
                ),
            ),
        ] {
            let (code, stdout, stderr) = tree.run(arch, true, &args, env);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{arch} {env:?}");
            assert_eq!(stderr, format!("install.ps1: {said}\n"), "{arch} {env:?}");
            assert_eq!(tree.said("log"), Vec::<String>::new());
        }
        let (code, _, stderr) = tree.run("AMD64", true, &["-Bogus"], &[]);
        assert_ne!(code, Some(0), "{stderr}");
        assert!(stderr.contains("Bogus"), "{stderr}");
        assert_eq!(tree.said("log"), Vec::<String>::new());
    }

    /// A `-Version` that is not one (empty, `v` alone, a path, a partial version) stops before any download.
    #[test]
    fn a_string_that_is_no_version_downloads_nothing() {
        let Some(tree) = Tree::new("version") else {
            return;
        };
        for bad in [
            "", "v", "../1.0.0", "1.0", "1..0.0", ".1.0.0", "1.0.0/x", "x1.0.0", "1.0.0 2",
        ] {
            let (code, stdout, stderr) = tree.run("AMD64", true, &["-Version", bad], &[]);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{bad}");
            assert_eq!(
                stderr,
                format!("install.ps1: not a version: {bad}\n"),
                "{bad}"
            );
            assert_eq!(tree.said("log"), Vec::<String>::new(), "{bad}");
        }
    }

    /// A binary that cannot be put in its place leaves nothing beside it: no partial copy.
    #[test]
    fn a_failed_move_leaves_no_copy_behind() {
        let Some(tree) = Tree::new("move") else {
            return;
        };
        let to = tree.root.join("to");
        // A directory where the binary goes: the move onto it fails.
        std::fs::create_dir_all(to.join("persia.exe")).unwrap();
        let to_arg = to.display().to_string();
        let version = tree.version.clone();
        let (code, _, stderr) =
            tree.run("AMD64", true, &["-Version", &version, "-To", &to_arg], &[]);
        assert_eq!(code, Some(1));
        assert!(
            stderr.starts_with(&format!(
                "install.ps1: could not put persia at {}: ",
                to.join("persia.exe").display()
            )),
            "{stderr}"
        );
        assert_eq!(Tree::names(&to), ["persia.exe"]);
    }
}
