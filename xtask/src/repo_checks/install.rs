//! The install script (ROADMAP 10.5.7): `scripts/install.sh`, POSIX `sh`, which installs `persia` from the archive
//! of a GitHub Release after checking the release's signature and the archive's checksum.
//!
//! - **What it downloads.** The archive of this machine's target, named as `scripts/dist.sh` names it, from the
//!   repository `Cargo.toml` names; the targets are `dist.sh`'s, but Windows (a `.zip`, and no `sh`).
//! - **How it checks.** The signature of `SHA256SUMS` with the `cosign verify-blob` command `docs/releasing.md`
//!   gives, for the identity of the release workflow on the tag; then the archive against its line of `SHA256SUMS`,
//!   before anything is unpacked. Without cosign it stops, unless told to go on without the signature.
//! - **What fails.** The tests run the script with `sh` in a tree of its own, with stand-ins for `curl` (which serves
//!   a release made here), `uname` and cosign: a platform with no archive, an archive that does not match its
//!   checksum, a signature that does not verify, a binary that is not the version, and a missing cosign each install
//!   nothing and exit non-zero. CI's `install` job runs it against the newest Release on Linux and macOS.

use super::dist::{bash_array, code, jobs, workspace_version};
use super::guides::read;
#[cfg(unix)]
use super::lint::{executable, sha256};

const SCRIPT: &str = "scripts/install.sh";

/// `(uname -s, uname -m, target)`: what the script reads on each machine it has an archive for, the names a 64-bit
/// machine of each kind gives.
#[cfg(unix)]
const MACHINES: [(&str, &str, &str); 6] = [
    ("Linux", "x86_64", "x86_64-unknown-linux-gnu"),
    ("Linux", "aarch64", "aarch64-unknown-linux-gnu"),
    ("Linux", "arm64", "aarch64-unknown-linux-gnu"),
    ("Darwin", "x86_64", "x86_64-apple-darwin"),
    ("Darwin", "arm64", "aarch64-apple-darwin"),
    ("Linux", "amd64", "x86_64-unknown-linux-gnu"),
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

/// The script is POSIX `sh`: its interpreter line says so, so shellcheck (`scripts/lint.sh` checks every
/// `scripts/*.sh`) reads it as `sh` and reports any bash in it, and it uses none of the bash its siblings use.
#[test]
fn the_script_is_posix_sh() {
    let script = read(SCRIPT);
    assert_eq!(script.lines().next(), Some("#!/bin/sh"));
    for line in script.lines().map(code) {
        for bash in [
            "local ",
            "[[",
            "pipefail",
            "function ",
            "${!",
            "$'",
            "<<<",
            "declare ",
        ] {
            assert!(
                !line.contains(bash),
                "{SCRIPT}: `{bash}` is not POSIX sh: {line}"
            );
        }
    }
    assert!(
        script.lines().any(|l| l == "set -eu"),
        "{SCRIPT}: no `set -eu`"
    );
}

/// It downloads from the repository the workspace names, and checks the signature with the command
/// `docs/releasing.md` gives a user, for the identity `scripts/dist.sh` signs as on a tag.
#[test]
fn the_script_checks_the_signature_with_the_documented_command() {
    let script = read(SCRIPT);
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let repository = manifest["workspace"]["package"]["repository"]
        .as_str()
        .unwrap();
    assert_eq!(constant(&script, "REPOSITORY"), repository);
    let dist = read("scripts/dist.sh");
    let issuer = dist
        .lines()
        .find_map(|l| l.strip_prefix("ISSUER="))
        .expect("scripts/dist.sh: ISSUER=");
    assert_eq!(constant(&script, "ISSUER"), issuer);
    assert_eq!(
        constant(&script, "API"),
        repository.replace("https://github.com/", "https://api.github.com/repos/") + "/releases"
    );
    let lines: Vec<&str> = script.lines().map(|l| code(l).trim()).collect();
    for line in [
        "identity=\"$REPOSITORY/.github/workflows/release.yml@refs/tags/$tag\"",
        "if ! said=\"$(cd \"$scratch\" && cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \\",
        "--certificate-identity \"$identity\" \\",
        "--certificate-oidc-issuer \"$ISSUER\" 2>&1)\"; then",
        "curl --proto '=https' --tlsv1.2 -fsSL -o \"$2\" \"$1\" || die \"could not download $1\"",
    ] {
        assert!(lines.contains(&line), "{SCRIPT}: no line `{line}`");
    }
    // The documented command, with the tag in place of `vX.Y.Z`.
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

/// The targets it knows are `scripts/dist.sh`'s, but Windows.
#[test]
fn the_script_knows_the_targets_dist_sh_builds() {
    let dist = read("scripts/dist.sh");
    let mut built: Vec<&str> = bash_array(&dist, "TARGETS")
        .into_iter()
        .filter(|t| !t.contains("-windows-"))
        .collect();
    built.sort_unstable();
    let mut known: Vec<&str> = vec![
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ];
    known.sort_unstable();
    assert_eq!(
        known, built,
        "scripts/dist.sh builds other targets than {SCRIPT} knows"
    );
    #[cfg(unix)]
    {
        let mut reached: Vec<&str> = MACHINES.iter().map(|m| m.2).collect();
        reached.sort_unstable();
        reached.dedup();
        assert_eq!(reached, built);
    }
}

#[test]
fn ci_s_install_job_runs_the_script_and_the_readme_names_it() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    let (_, job) = all
        .iter()
        .find(|(name, _)| *name == "install")
        .expect("ci.yml: the job `install`");
    let text = job.join("\n");
    for needle in [
        "os: [ubuntu-latest, macos-latest, windows-latest]",
        "sh scripts/install.sh --version \"$tag\" --to \"$RUNNER_TEMP/bin\"",
        "bash scripts/dist.sh cosign-install \"$RUNNER_TEMP/cosign\"",
        "--no-signature",
    ] {
        assert!(
            text.contains(needle),
            "ci.yml: the install job lacks `{needle}`"
        );
    }
    for page in [
        "README.md",
        "website/src/content/docs/guide/getting-started.md",
        "docs/releasing.md",
    ] {
        assert!(
            read(page).contains(
                "https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.sh"
            ),
            "{page} does not give the address of the install script"
        );
    }
}

/// A `curl` for the tests, which downloads nothing: it takes the script's one form of call, writes the address to
/// `$FAKE_SERVED/log`, and answers with the file at the address's path (without `https://`) under `$FAKE_SERVED`, or
/// fails as a 404 makes `curl -f` fail when there is none.
#[cfg(unix)]
pub(super) const FAKE_CURL: &str = r#"#!/bin/sh
[ "$#" = 7 ] && [ "$1" = --proto ] && [ "$2" = =https ] && [ "$3" = --tlsv1.2 ] && [ "$4" = -fsSL ] \
    && [ "$5" = -o ] || exit 64
echo "$7" >> "$FAKE_SERVED/log"
[ -f "$FAKE_SERVED/${7#https://}" ] || exit 22
cp "$FAKE_SERVED/${7#https://}" "$6"
"#;

/// A `uname` that says it is `FAKE_OS` (`-s`) on `FAKE_ARCH` (`-m`).
#[cfg(unix)]
const FAKE_UNAME: &str = r#"#!/bin/sh
case "$1" in
    -s) echo "$FAKE_OS" ;;
    -m) echo "$FAKE_ARCH" ;;
    *) exit 64 ;;
esac
"#;

/// A cosign for the tests, which cannot use the real one (the signatures it checks are made by GitHub's identity
/// token): it says it is `FAKE_COSIGN_VERSION` (by default 3.1.6, in the form of the real one's `cosign version`), and
/// takes the script's call and no other, in the directory of the files, and passes when the bundle holds
/// the `cksum` of `SHA256SUMS` and the identity asked for, as the tree signs them.
#[cfg(unix)]
pub(super) const FAKE_COSIGN: &str = r#"#!/bin/sh
if [ "$#" = 1 ] && [ "$1" = version ]; then
    printf 'cosign: A tool for Container Signing\n\nGitVersion:    %s\nGitCommit:     0\n' "${FAKE_COSIGN_VERSION:-v3.1.6}"
    exit 0
fi
[ "$#" = 8 ] && [ "$1" = verify-blob ] && [ "$2" = SHA256SUMS ] && [ "$3" = --bundle ] \
    && [ "$4" = SHA256SUMS.sigstore.json ] && [ "$5" = --certificate-identity ] \
    && [ "$7" = --certificate-oidc-issuer ] && [ "$8" = https://token.actions.githubusercontent.com ] || exit 64
echo "$6" >> "$FAKE_SERVED/cosign"
if [ "$(cat SHA256SUMS.sigstore.json)" != "$(cksum < SHA256SUMS)|$6" ]; then
    echo "Error: none of the signatures verify" >&2
    exit 1
fi
echo "Verified OK" >&2
"#;

/// An `ldd` that says it is glibc's, or musl's with `FAKE_MUSL` set, as each answers `--version`.
#[cfg(unix)]
const FAKE_LDD: &str = r#"#!/bin/sh
[ "$#" = 1 ] && [ "$1" = --version ] || exit 64
if [ -n "${FAKE_MUSL:-}" ]; then
    echo "musl libc (x86_64)" >&2
    exit 1
fi
echo "ldd (GNU libc) 2.39"
"#;

/// A `chmod` that fails with `FAKE_CHMOD_FAILS` set, after the copy it is asked about was written.
#[cfg(unix)]
const FAKE_CHMOD: &str = r#"#!/bin/sh
[ -z "${FAKE_CHMOD_FAILS:-}" ] || exit 1
exec /bin/chmod "$@"
"#;

/// The first lines of the API's answer to `releases?per_page=1` as GitHub gave it on 2026-12-14 (indented, the
/// author's object before `tag_name`), closed after them, with the version as `@VERSION@`.
#[cfg(unix)]
pub(super) const REAL_ANSWER: &str = r#"[
  {
    "url": "https://api.github.com/repos/tomiok/persiaDB/releases/481122915",
    "assets_url": "https://api.github.com/repos/tomiok/persiaDB/releases/481122915/assets",
    "upload_url": "https://uploads.github.com/repos/tomiok/persiaDB/releases/481122915/assets{?name,label}",
    "html_url": "https://github.com/tomiok/persiaDB/releases/tag/v@VERSION@",
    "id": 481122915,
    "author": {
      "login": "github-actions[bot]",
      "id": 41898282,
      "node_id": "MDM6Qm90NDE4OTgyODI=",
      "avatar_url": "https://avatars.githubusercontent.com/in/15368?v=4",
      "gravatar_id": "",
      "url": "https://api.github.com/users/github-actions%5Bbot%5D",
      "html_url": "https://github.com/apps/github-actions",
      "followers_url": "https://api.github.com/users/github-actions%5Bbot%5D/followers",
      "following_url": "https://api.github.com/users/github-actions%5Bbot%5D/following{/other_user}",
      "gists_url": "https://api.github.com/users/github-actions%5Bbot%5D/gists{/gist_id}",
      "starred_url": "https://api.github.com/users/github-actions%5Bbot%5D/starred{/owner}{/repo}",
      "subscriptions_url": "https://api.github.com/users/github-actions%5Bbot%5D/subscriptions",
      "organizations_url": "https://api.github.com/users/github-actions%5Bbot%5D/orgs",
      "repos_url": "https://api.github.com/users/github-actions%5Bbot%5D/repos",
      "events_url": "https://api.github.com/users/github-actions%5Bbot%5D/events{/privacy}",
      "received_events_url": "https://api.github.com/users/github-actions%5Bbot%5D/received_events",
      "type": "Bot",
      "user_view_type": "public",
      "site_admin": false
    },
    "node_id": "RE_kwDOVCjuyc4crVpj",
    "tag_name": "v@VERSION@",
    "target_commitish": "main",
    "name": "v@VERSION@",
    "draft": false,
    "immutable": true,
    "prerelease": true,
    "created_at": "2026-12-14T04:43:07Z",
    "updated_at": "2026-12-14T04:50:18Z",
    "published_at": "2026-12-14T04:50:18Z"
  }
]
"#;

/// A tree of its own for a copy of the script, with stand-ins for what it reaches outside: `bin/` holds `curl` and
/// `uname`, `cosign/` a cosign, and `served/` a Release of `version` as GitHub would serve it (an archive for each of
/// the four targets, whose `persia` prints `persia <version>`, `SHA256SUMS`, and a bundle signed for the tag) and the
/// API's answer naming it as the newest release.
#[cfg(unix)]
struct Tree {
    root: std::path::PathBuf,
    version: String,
}

#[cfg(unix)]
impl Tree {
    fn new(test: &str) -> Self {
        use std::fmt::Write as _;
        let root = std::env::temp_dir().join(format!(
            "persia-xtask-install-{test}-{}",
            std::process::id()
        ));
        if root.exists() {
            std::fs::remove_dir_all(&root).unwrap();
        }
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        executable(&root.join(SCRIPT), &read(SCRIPT));
        executable(&root.join("bin/curl"), FAKE_CURL);
        executable(&root.join("bin/uname"), FAKE_UNAME);
        executable(&root.join("bin/ldd"), FAKE_LDD);
        executable(&root.join("bin/chmod"), FAKE_CHMOD);
        executable(&root.join("cosign/cosign"), FAKE_COSIGN);
        let tree = Self {
            root,
            version: workspace_version(),
        };
        let release = tree.release();
        std::fs::create_dir_all(&release).unwrap();
        let mut sums = String::new();
        for target in [
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "aarch64-apple-darwin",
        ] {
            let archive = tree.archive(target, &format!("persia {}", tree.version));
            writeln!(sums, "{}  {archive}", sha256(&release.join(&archive))).unwrap();
        }
        // The Windows archive is listed as in a real release, and never downloaded.
        writeln!(
            sums,
            "{}  persia-v{}-x86_64-pc-windows-msvc.zip",
            "0".repeat(64),
            tree.version
        )
        .unwrap();
        tree.sums(&sums);
        tree.api(&format!(
            "[\n  {{\n    \"url\": \"x\",\n    \"tag_name\": \"v{}\",\n    \"body\": \"Not \\\"tag_name\\\": \\\"v9.9.9\\\", a decoy.\"\n  }}\n]\n",
            tree.version
        ));
        tree
    }

    /// The directory of the release's files.
    fn release(&self) -> std::path::PathBuf {
        self.root.join(format!(
            "served/github.com/tomiok/persiaDB/releases/download/v{}",
            self.version
        ))
    }

    /// Writes the archive of `target` into the release, with a `persia` that prints `says`, and returns its name.
    fn archive(&self, target: &str, says: &str) -> String {
        let stem = format!("persia-v{}-{target}", self.version);
        let staging = self.root.join("staging");
        if staging.exists() {
            std::fs::remove_dir_all(&staging).unwrap();
        }
        executable(
            &staging.join(&stem).join("persia"),
            &format!("#!/bin/sh\necho '{says}'\n"),
        );
        let archive = format!("{stem}.tar.gz");
        let tar = std::process::Command::new("tar")
            .arg("-czf")
            .arg(self.release().join(&archive))
            .arg("-C")
            .arg(&staging)
            .arg(&stem)
            .status()
            .unwrap();
        assert!(tar.success());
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

    /// Runs the script with `sh` on the machine `os`/`arch`, with or without cosign on the PATH: its exit code,
    /// standard output and standard error. Each run starts with an empty log of `curl` and cosign.
    fn run(
        &self,
        machine: (&str, &str),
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
        let out = std::process::Command::new("sh")
            .arg(self.root.join(SCRIPT))
            .args(args)
            .env("PATH", dirs.join(":"))
            .env("FAKE_SERVED", self.root.join("served"))
            .env("FAKE_OS", machine.0)
            .env("FAKE_ARCH", machine.1)
            .env("TMPDIR", self.root.join("tmp"))
            .env("HOME", self.root.join("home"))
            .env_remove("PERSIA_INSTALL_DIR")
            .env_remove("PERSIA_NO_SIGNATURE")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        // Whatever happened, the run left no scratch directory behind.
        let left = std::fs::read_dir(self.root.join("tmp")).unwrap().count();
        assert_eq!(
            left, 0,
            "a run of {SCRIPT} {args:?} left its scratch directory"
        );
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    /// The addresses `curl` was asked for in the last run, and the identities cosign was asked about.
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

    /// What the directory `dir` of the tree holds, by name.
    fn held(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join(dir))
            .map(|d| {
                d.map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

#[cfg(unix)]
impl Drop for Tree {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            std::fs::remove_dir_all(&self.root).unwrap();
        }
    }
}

/// Whether a cosign is on this machine's own PATH, which a test of a machine without one cannot take away.
#[cfg(unix)]
pub(super) fn cosign_installed() -> bool {
    std::process::Command::new("sh")
        .args(["-c", "command -v cosign"])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// On each machine it knows, the script downloads that target's archive (a name `scripts/dist.sh names` prints),
/// the checksum file and its signature, checks both, and installs the binary into the directory asked for.
#[cfg(unix)]
#[test]
fn the_archive_of_each_machine_is_checked_and_installed() {
    use std::os::unix::fs::PermissionsExt as _;
    let tree = Tree::new("machines");
    let names = super::dist::listed("names");
    let version = tree.version.clone();
    for (os, arch, target) in MACHINES {
        let to = format!("to-{os}-{arch}");
        let to_path = tree.root.join(&to);
        let (code, stdout, stderr) = tree.run(
            (os, arch),
            true,
            &["--version", &version, "--to", to_path.to_str().unwrap()],
            &[],
        );
        assert_eq!(
            (code, stderr.as_str()),
            (Some(0), ""),
            "{os} {arch}: {stdout}"
        );
        let archive = format!("persia-v{version}-{target}.tar.gz");
        assert!(
            names.contains(&archive),
            "{archive} is not a name of scripts/dist.sh"
        );
        assert_eq!(
            tree.said("log"),
            [
                tree.url(&archive),
                tree.url("SHA256SUMS"),
                tree.url("SHA256SUMS.sigstore.json")
            ]
        );
        let identity = format!(
            "https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v{version}"
        );
        assert_eq!(tree.said("cosign"), [identity.as_str()]);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(
            lines[..4],
            [
                format!(
                    "install.sh: persia {version} for {target}, from https://github.com/tomiok/persiaDB/releases/download/v{version}"
                ),
                format!("install.sh: SHA256SUMS is signed by {identity}"),
                format!("install.sh: {archive} matches SHA256SUMS"),
                format!(
                    "install.sh: installed {}/persia (persia {version})",
                    to_path.display()
                ),
            ],
            "{stdout}"
        );
        assert_eq!(tree.held(&to), ["persia"]);
        let installed = to_path.join("persia");
        assert_eq!(
            std::fs::read_to_string(&installed).unwrap(),
            format!("#!/bin/sh\necho 'persia {version}'\n")
        );
        assert_eq!(
            std::fs::metadata(&installed).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    // A `v` before the version is the tag's, and a binary there already is replaced.
    let to = tree.root.join("to-Linux-x86_64");
    std::fs::write(to.join("persia"), "an older persia").unwrap();
    let tagged = format!("v{version}");
    let (code, _, stderr) = tree.run(
        ("Linux", "x86_64"),
        true,
        &["--version", &tagged, "--to", to.to_str().unwrap()],
        &[],
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        std::fs::read_to_string(to.join("persia"))
            .unwrap()
            .contains(&format!("persia {version}"))
    );
    assert_eq!(tree.held("to-Linux-x86_64"), ["persia"]);
}

/// The defaults: the newest Release of the API's list (its first, a pre-release included; a field-like text in its
/// notes is not the field), and `$PERSIA_INSTALL_DIR`, else `$HOME/.local/bin`.
#[cfg(unix)]
#[test]
fn the_defaults_are_the_newest_release_and_the_user_s_bin_directory() {
    let tree = Tree::new("defaults");
    let api = "https://api.github.com/repos/tomiok/persiaDB/releases?per_page=1";
    let (code, stdout, stderr) = tree.run(("Darwin", "arm64"), true, &[], &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(tree.said("log")[0], api);
    assert_eq!(tree.held("home/.local/bin"), ["persia"]);
    assert!(stdout.ends_with(&format!(
        "install.sh: {}/home/.local/bin is not on your PATH: add it, or run {0}/home/.local/bin/persia\n",
        tree.root.display()
    )));
    let elsewhere = tree.root.join("elsewhere");
    let (code, _, stderr) = tree.run(
        ("Darwin", "arm64"),
        true,
        &[],
        &[("PERSIA_INSTALL_DIR", elsewhere.to_str().unwrap())],
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(tree.held("elsewhere"), ["persia"]);
    // The API's answer on one line.
    tree.api(&format!(
        "[{{\"url\":\"x\",\"tag_name\":\"v{}\",\"name\":\"v{0}\",\"prerelease\":true}}]",
        tree.version
    ));
    let (code, _, stderr) = tree.run(("Darwin", "arm64"), true, &[], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    // The answer as GitHub gives it.
    tree.api(&REAL_ANSWER.replace("@VERSION@", &tree.version));
    std::fs::remove_dir_all(tree.root.join("home")).unwrap();
    let (code, _, stderr) = tree.run(("Darwin", "arm64"), true, &[], &[]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(tree.held("home/.local/bin"), ["persia"]);
    // No release, or no answer: nothing is downloaded but the question.
    tree.api("[]\n");
    let (code, stdout, stderr) = tree.run(("Darwin", "arm64"), true, &[], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(
        stderr,
        "install.sh: https://api.github.com/repos/tomiok/persiaDB/releases names no release\n"
    );
    assert_eq!(tree.said("log"), [api]);
    std::fs::remove_dir_all(tree.root.join("served/api.github.com")).unwrap();
    let (code, _, stderr) = tree.run(("Darwin", "arm64"), true, &[], &[]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.ends_with("name one with --version X.Y.Z\n"),
        "{stderr}"
    );
}

/// An archive that does not match its line of `SHA256SUMS`, or that has none, installs nothing; nor does a
/// `SHA256SUMS` rewritten to match a changed archive, whose signature no longer verifies, or a binary that is not
/// the version asked for.
#[cfg(unix)]
#[test]
fn an_archive_that_fails_its_checksum_or_signature_installs_nothing() {
    let tree = Tree::new("refused");
    let version = tree.version.clone();
    let archive = format!("persia-v{version}-x86_64-unknown-linux-gnu.tar.gz");
    let served = tree.release().join(&archive);
    let original = std::fs::read(&served).unwrap();
    let sums = std::fs::read_to_string(tree.release().join("SHA256SUMS")).unwrap();
    let to = tree.root.join("to");
    let refused = |cosign: bool, args: &[&str], env: &[(&str, &str)], needle: &str| {
        let mut all = vec!["--version", version.as_str(), "--to", to.to_str().unwrap()];
        all.extend_from_slice(args);
        let (code, stdout, stderr) = tree.run(("Linux", "x86_64"), cosign, &all, env);
        assert_eq!(code, Some(1), "{args:?}: {stdout}{stderr}");
        assert!(stderr.starts_with("install.sh: "), "{stderr}");
        assert!(stderr.contains(needle), "{args:?}: {stderr}");
        assert!(!to.exists(), "{args:?}: {:?}", tree.held("to"));
        (stdout, stderr)
    };

    // One byte more: the archive's SHA-256 is not the one listed, with or without the signature's check.
    let mut changed = original.clone();
    changed.push(0);
    std::fs::write(&served, &changed).unwrap();
    let (stdout, _) = refused(
        true,
        &[],
        &[],
        &format!("{archive} does not match SHA256SUMS (its SHA-256 is "),
    );
    assert!(stdout.contains("SHA256SUMS is signed by"), "{stdout}");
    refused(true, &["--no-signature"], &[], "nothing is installed");
    // SHA256SUMS rewritten to match the changed archive: its signature fails, before the archive is looked at.
    let changed_sum = sha256(&served);
    let line = sums
        .lines()
        .find(|l| l.ends_with(&archive))
        .unwrap()
        .to_owned();
    let rewritten = sums.replace(&line, &format!("{changed_sum}  {archive}"));
    std::fs::write(tree.release().join("SHA256SUMS"), &rewritten).unwrap();
    refused(
        true,
        &[],
        &[],
        "the signature of SHA256SUMS does not verify for https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v",
    );
    std::fs::write(tree.release().join("SHA256SUMS"), &sums).unwrap();
    std::fs::write(&served, &original).unwrap();

    // A checksum file without the archive's line, or with two.
    tree.sums(&sums.replace(&format!("{line}\n"), ""));
    refused(
        true,
        &[],
        &[],
        &format!("SHA256SUMS of v{version} has no line for {archive}"),
    );
    tree.sums(&format!("{sums}{line}\n"));
    refused(true, &[], &[], "has more than one line for");
    // A line for a file whose name only looks like it: `.` is not any character.
    tree.sums(&sums.replace(
        &format!("  {archive}"),
        &format!("  {}", archive.replace(".tar.gz", "xtarxgz")),
    ));
    refused(true, &[], &[], "has no line for");
    tree.sums(&sums);

    // A binary that does not say it is the version.
    let name = tree.archive("x86_64-unknown-linux-gnu", "persia 0.0.1");
    let fresh = sums.replace(
        &line,
        &format!("{}  {name}", sha256(&tree.release().join(&name))),
    );
    tree.sums(&fresh);
    refused(
        true,
        &[],
        &[],
        &format!("printed `persia 0.0.1`, not `persia {version}`"),
    );
}

/// Without cosign it stops before downloading anything, unless `--no-signature` or `PERSIA_NO_SIGNATURE` tells it to
/// go on with the checksum alone, which it then says.
#[cfg(unix)]
#[test]
fn without_cosign_it_installs_only_when_told_to() {
    if cosign_installed() {
        eprintln!("skipped: this machine has a cosign of its own on the PATH");
        return;
    }
    let tree = Tree::new("no-cosign");
    let version = tree.version.clone();
    let to = tree.root.join("to");
    let run = |args: &[&str], env: &[(&str, &str)]| {
        let mut all = vec!["--version", version.as_str(), "--to", to.to_str().unwrap()];
        all.extend_from_slice(args);
        tree.run(("Linux", "aarch64"), false, &all, env)
    };
    for env in [&[][..], &[("PERSIA_NO_SIGNATURE", "0")]] {
        let (code, stdout, stderr) = run(&[], env);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{env:?}: {stderr}");
        assert!(
            stderr.starts_with(
                "install.sh: cosign is not installed, so the release's signature cannot be checked"
            ) && stderr.contains("run again with --no-signature"),
            "{stderr}"
        );
        assert_eq!(tree.said("log"), Vec::<String>::new());
        assert!(!to.exists());
    }
    let archive = format!("persia-v{version}-aarch64-unknown-linux-gnu.tar.gz");
    for (args, env) in [
        (&["--no-signature"][..], &[][..]),
        (&[], &[("PERSIA_NO_SIGNATURE", "1")]),
    ] {
        std::fs::remove_dir_all(&to).ok();
        let (code, stdout, stderr) = run(args, env);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        assert!(
            stdout.contains(
                "install.sh: the signature is not checked (--no-signature): only the checksum vouches for the download\n"
            ),
            "{stdout}"
        );
        assert_eq!(
            tree.said("log"),
            [tree.url(&archive), tree.url("SHA256SUMS")]
        );
        assert_eq!(tree.held("to"), ["persia"]);
    }
}

/// A machine no archive is built for, and arguments that are not the script's, stop before any download.
#[cfg(unix)]
#[test]
fn an_unknown_machine_or_argument_downloads_nothing() {
    let tree = Tree::new("unknown");
    for (machine, needle, env) in [
        (
            ("FreeBSD", "amd64"),
            "no archive is built for the operating system FreeBSD",
            &[][..],
        ),
        (
            ("Linux", "armv7l"),
            "no archive is built for the architecture armv7l",
            &[],
        ),
        (
            ("Linux", "i686"),
            "no archive is built for the architecture i686",
            &[],
        ),
        (
            ("Darwin", "ppc"),
            "no archive is built for the architecture ppc",
            &[],
        ),
        // The Linux archives link glibc: a musl system (Alpine) gets none.
        (
            ("Linux", "x86_64"),
            "no archive is built for Linux with the musl C library",
            &[("FAKE_MUSL", "1")],
        ),
    ] {
        let (code, stdout, stderr) = tree.run(machine, true, &["--version", "1.2.3"], env);
        assert_eq!(
            (code, stdout.as_str()),
            (Some(1), ""),
            "{machine:?}: {stderr}"
        );
        assert_eq!(
            stderr,
            format!(
                "install.sh: {needle}: build from source with `cargo install persia-cli` (with --version X.Y.Z for a pre-release)\n"
            )
        );
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{machine:?}");
    }
    let usage = "usage: sh install.sh [--version X.Y.Z] [--to <dir>] [--no-signature]\n";
    for help in ["--help", "-h"] {
        let (code, stdout, stderr) = tree.run(("Linux", "x86_64"), true, &[help], &[]);
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (Some(0), usage, ""),
            "{help}"
        );
    }
    for (args, said) in [
        (&["--version"][..], usage.to_owned()),
        (&["--to"], usage.to_owned()),
        (
            &["--yes"],
            format!("install.sh: unknown argument: --yes\n{usage}"),
        ),
    ] {
        let (code, stdout, stderr) = tree.run(("Linux", "x86_64"), true, args, &[]);
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (Some(2), "", said.as_str()),
            "{args:?}"
        );
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{args:?}");
    }
    // A missing release: the download that fails names its address, and nothing is installed.
    let to = tree.root.join("to");
    let (code, _, stderr) = tree.run(
        ("Linux", "x86_64"),
        true,
        &["--version", "9.9.9", "--to", to.to_str().unwrap()],
        &[],
    );
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr,
        "install.sh: could not download https://github.com/tomiok/persiaDB/releases/download/v9.9.9/persia-v9.9.9-x86_64-unknown-linux-gnu.tar.gz\n"
    );
    assert!(!to.exists());
}

/// A cosign older than 3.1.3 (GHSA-fx35-mq7g-6g98: an older one can pass a bundle without checking its identity), or
/// one whose version cannot be read, is not used, and nothing is downloaded; `--no-signature` does not ask it. A copy
/// that fails after it was written leaves nothing beside the binary already there.
#[cfg(unix)]
#[test]
fn an_old_cosign_or_a_failed_copy_installs_nothing() {
    let tree = Tree::new("old-cosign");
    let to = tree.root.join("to");
    let version = tree.version.clone();
    let run = |env: &[(&str, &str)], args: &[&str]| {
        let mut all = vec!["--version", version.as_str(), "--to", to.to_str().unwrap()];
        all.extend_from_slice(args);
        tree.run(("Linux", "x86_64"), true, &all, env)
    };
    for old in ["v3.1.2", "v3.0.9", "v3.0.10", "v2.6.5", "2.4.1", "v0.9.0"] {
        let (code, stdout, stderr) = run(&[("FAKE_COSIGN_VERSION", old)], &[]);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{old}: {stderr}");
        assert!(
            stderr.starts_with(&format!(
                "install.sh: cosign {} is older than the 3.1.3 docs/releasing.md asks for",
                old.trim_start_matches('v')
            )),
            "{old}: {stderr}"
        );
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{old}");
        assert_eq!(tree.said("cosign"), Vec::<String>::new(), "{old}");
        assert!(!to.exists(), "{old}");
    }
    // A version it cannot read, or one too long for `[` to compare, is refused too.
    for unread in ["devel", "v99999999999999999999.0.0"] {
        let (code, _, stderr) = run(&[("FAKE_COSIGN_VERSION", unread)], &[]);
        assert_eq!(code, Some(1), "{unread}: {stderr}");
        assert!(
            stderr.starts_with("install.sh: could not read the version of cosign")
                && stderr.contains("run again with --no-signature"),
            "{unread}: {stderr}"
        );
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{unread}");
    }
    let (code, _, stderr) = run(&[("FAKE_COSIGN_VERSION", "v2.0.0")], &["--no-signature"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(tree.said("cosign"), Vec::<String>::new());
    std::fs::remove_dir_all(&to).unwrap();
    for new in [
        "v3.1.3", "v3.1.10", "v3.2.0", "v3.10.0", "v4.0.0", "v10.0.0",
    ] {
        let (code, _, stderr) = run(&[("FAKE_COSIGN_VERSION", new)], &[]);
        assert_eq!(code, Some(0), "{new}: {stderr}");
        assert_eq!(tree.said("cosign").len(), 1, "{new}");
    }
    // The copy is written, then cannot be made executable: it goes, and the binary already there stays.
    let before = std::fs::read(to.join("persia")).unwrap();
    let (code, _, stderr) = run(&[("FAKE_CHMOD_FAILS", "1")], &[]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.starts_with("install.sh: could not make "),
        "{stderr}"
    );
    assert_eq!(tree.held("to"), ["persia"]);
    assert_eq!(std::fs::read(to.join("persia")).unwrap(), before);
}

/// Windows has an archive, a `.zip` this script does not install: it names `scripts/install.ps1`, and downloads nothing.
#[cfg(unix)]
#[test]
fn windows_is_sent_to_its_zip() {
    let tree = Tree::new("windows");
    for os in [
        "MINGW64_NT-10.0-26100",
        "MSYS_NT-10.0-26100",
        "CYGWIN_NT-10.0-26100",
    ] {
        let (code, stdout, stderr) = tree.run((os, "x86_64"), true, &["--version", "1.2.3"], &[]);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{os}: {stderr}");
        assert!(
            stderr.starts_with(
                "install.sh: this script installs the .tar.gz archives of Linux and macOS: on Windows, run scripts/install.ps1 in PowerShell"
            ),
            "{os}: {stderr}"
        );
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{os}");
    }
}

/// A `--version` that is not one (empty, `v` alone, a path, a partial version) stops before any download.
#[cfg(unix)]
#[test]
fn a_string_that_is_no_version_downloads_nothing() {
    let tree = Tree::new("no-version");
    for version in [
        "", "1.2", "1.2.x", "../1.2.3", "1.2.3/x", "-1.2.3", "1..2.3", ".1.2.3", "1.2.3 4",
    ] {
        let (code, stdout, stderr) =
            tree.run(("Linux", "x86_64"), true, &["--version", version], &[]);
        assert_eq!(
            (code, stdout.as_str()),
            (Some(1), ""),
            "{version}: {stderr}"
        );
        assert_eq!(
            stderr,
            format!(
                "install.sh: not a version: {}\n",
                version.trim_start_matches('v')
            ),
            "{version}"
        );
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{version}");
    }
    // `v` alone is no version either, and does not stand for the newest release.
    let (code, stdout, stderr) = tree.run(("Linux", "x86_64"), true, &["--version", "v"], &[]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (Some(1), "", "install.sh: not a version: v\n")
    );
    assert_eq!(tree.said("log"), Vec::<String>::new());
}
