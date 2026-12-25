//! The Homebrew tap (ROADMAP 10.5.6): `scripts/tap.sh` writes the formulae `persia.rb` and `persia-server.rb` of
//! `tomiok/homebrew-persia` from the `SHA256SUMS` of a Release, after checking that file's signature.
//!
//! - **What it reads.** `SHA256SUMS` and its signature, from the repository `Cargo.toml` names, for the tag it is
//!   given; the signature with the `cosign verify-blob` command `scripts/install.sh` runs and `docs/releasing.md`
//!   gives. It downloads no archive.
//! - **What it writes.** A formula for each binary `scripts/dist.sh` archives, with an address and a `sha256` for
//!   each of its targets but Windows. The two formulae of `v0.1.0-alpha`, written from that Release's own
//!   `SHA256SUMS`, are held here byte for byte: they are what the tap holds.
//! - **What fails.** The tests run the script with `bash` in a tree of its own, with stand-ins for `curl` (which
//!   serves a release made here), cosign and `mv`: a signature that does not verify, a missing or old cosign, a
//!   checksum file without exactly one line for an archive, and a tag that is no release's each write nothing and
//!   exit non-zero; a move that fails leaves no copy, and the second one leaves the first formula written.
//! - **Not covered.** The tap's own workflow and README are files of the tap, which nothing here reads; and what
//!   `brew` makes of a formula is shown by CI's `brew` job alone, on the tap as it is.

use super::dist::{bash_array, code, jobs};
use super::guides::read;
#[cfg(unix)]
use super::install::{FAKE_COSIGN, FAKE_CURL, cosign_installed};
#[cfg(unix)]
use super::lint::executable;

const SCRIPT: &str = "scripts/tap.sh";

/// The first Release, whose formulae the tap was started with.
const TAG: &str = "v0.1.0-alpha";

/// `SHA256SUMS` of the Release `v0.1.0-alpha`, as published on 2026-12-14: ten lines, the two Windows archives
/// among them, which no formula names.
const SUMS: &str = "\
cd0eb78a9a4472a388b7a2b7a174282ce63a7030de44752a44beba01614074f6  persia-server-v0.1.0-alpha-aarch64-apple-darwin.tar.gz
2dc9f9b23704a586aaf5552ab6092825917febe63222d3990a3d6c7f87c20338  persia-server-v0.1.0-alpha-aarch64-unknown-linux-gnu.tar.gz
9e19e2ccba264f550e7456f7849b72fae811c1ff5f3a41d227b6320464079a8a  persia-server-v0.1.0-alpha-x86_64-apple-darwin.tar.gz
623e96115c7682722e588143313d0d7e28957b8e47e74668620612b9f62b8779  persia-server-v0.1.0-alpha-x86_64-pc-windows-msvc.zip
3ebf06c126e1ebc5fd5116785e81840ff2a6ff0e996b5796f1acdb48c90dfd2e  persia-server-v0.1.0-alpha-x86_64-unknown-linux-gnu.tar.gz
5592b0a680421d8f2599ca971ed1f0ea665d9ef093ee600f47b721fa7439de33  persia-v0.1.0-alpha-aarch64-apple-darwin.tar.gz
aeb0d20254a34a1e6464e1792e6da382cc5cfe5195aa2c89ea84d41a123de450  persia-v0.1.0-alpha-aarch64-unknown-linux-gnu.tar.gz
9364f444a0f3c8432f2b872024e46473bdd833ccacbd0d777cbeb8ed819c9a81  persia-v0.1.0-alpha-x86_64-apple-darwin.tar.gz
d36a2da31e7c98a6f440b5cf3b85e652153215460e49e5290b9eaba940238614  persia-v0.1.0-alpha-x86_64-pc-windows-msvc.zip
5b4abee4262ca3214b48c9959c5a577065a55716e6c62ad2a6a37e38705e5a59  persia-v0.1.0-alpha-x86_64-unknown-linux-gnu.tar.gz
";

/// `Formula/persia.rb` for that `SHA256SUMS`.
const PERSIA: &str = r##"# Written by scripts/tap.sh of https://github.com/tomiok/persiaDB from the SHA256SUMS of its Release v0.1.0-alpha.
# Not edited by hand: the tap's `update` workflow writes it again for each Release.
class Persia < Formula
  desc "Command-line tool of Persia DB, an embedded single-file search database"
  homepage "https://tomiok.github.io/persiaDB/"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-v0.1.0-alpha-aarch64-apple-darwin.tar.gz"
      sha256 "5592b0a680421d8f2599ca971ed1f0ea665d9ef093ee600f47b721fa7439de33"
    end
    on_intel do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-v0.1.0-alpha-x86_64-apple-darwin.tar.gz"
      sha256 "9364f444a0f3c8432f2b872024e46473bdd833ccacbd0d777cbeb8ed819c9a81"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-v0.1.0-alpha-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "aeb0d20254a34a1e6464e1792e6da382cc5cfe5195aa2c89ea84d41a123de450"
    end
    on_intel do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-v0.1.0-alpha-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "5b4abee4262ca3214b48c9959c5a577065a55716e6c62ad2a6a37e38705e5a59"
    end
  end

  def install
    bin.install "persia"
  end

  test do
    assert_equal "persia #{version}\n", shell_output("#{bin}/persia --version")
  end
end
"##;

/// `Formula/persia-server.rb` for that `SHA256SUMS`.
const PERSIA_SERVER: &str = r##"# Written by scripts/tap.sh of https://github.com/tomiok/persiaDB from the SHA256SUMS of its Release v0.1.0-alpha.
# Not edited by hand: the tap's `update` workflow writes it again for each Release.
class PersiaServer < Formula
  desc "Server of Persia DB over gRPC, an embedded single-file search database"
  homepage "https://tomiok.github.io/persiaDB/"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-server-v0.1.0-alpha-aarch64-apple-darwin.tar.gz"
      sha256 "cd0eb78a9a4472a388b7a2b7a174282ce63a7030de44752a44beba01614074f6"
    end
    on_intel do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-server-v0.1.0-alpha-x86_64-apple-darwin.tar.gz"
      sha256 "9e19e2ccba264f550e7456f7849b72fae811c1ff5f3a41d227b6320464079a8a"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-server-v0.1.0-alpha-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "2dc9f9b23704a586aaf5552ab6092825917febe63222d3990a3d6c7f87c20338"
    end
    on_intel do
      url "https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/persia-server-v0.1.0-alpha-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "3ebf06c126e1ebc5fd5116785e81840ff2a6ff0e996b5796f1acdb48c90dfd2e"
    end
  end

  def install
    bin.install "persia-server"
  end

  test do
    assert_equal "persia-server #{version}\n", shell_output("#{bin}/persia-server --version")
  end
end
"##;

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

/// The fields of an entry `a|b|c` of the script's `FORMULAE`.
fn formulae(script: &str) -> Vec<(&str, &str, &str)> {
    bash_array(script, "FORMULAE")
        .into_iter()
        .map(|entry| {
            let fields: Vec<&str> = entry.trim_matches('"').splitn(3, '|').collect();
            assert_eq!(fields.len(), 3, "{SCRIPT}: FORMULAE entry {entry}");
            (fields[0], fields[1], fields[2])
        })
        .collect()
}

/// It reads the release of the repository the workspace names, and checks the signature with the lines
/// `scripts/install.sh` runs: the command `docs/releasing.md` gives, for the identity of the release workflow on the
/// tag, with a cosign that is new enough to check it.
#[test]
fn the_script_checks_the_signature_as_the_install_script_does() {
    let script = read(SCRIPT);
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let package = &manifest["workspace"]["package"];
    assert_eq!(
        constant(&script, "REPOSITORY"),
        package["repository"].as_str().unwrap()
    );
    assert_eq!(
        constant(&script, "HOMEPAGE"),
        package["homepage"].as_str().unwrap()
    );
    assert_eq!(
        constant(&script, "LICENSE"),
        package["license"].as_str().unwrap()
    );
    let install = read("scripts/install.sh");
    let lines =
        |text: &str| -> Vec<String> { text.lines().map(|l| code(l).trim().to_owned()).collect() };
    let (ours, theirs) = (lines(&script), lines(&install));
    let mut shared = 0;
    for line in &theirs {
        let signature = line.starts_with("ISSUER=")
            || line.starts_with("identity=")
            || line.contains("cosign verify-blob")
            || line.contains("--certificate-")
            || line.starts_with("cosign=\"$(cosign version")
            || line.starts_with("major=")
            || line.starts_with("minor=")
            || line.starts_with("patch=")
            || line.starts_with("if [ \"$major\"")
            || (line.starts_with("curl --proto") && line.contains("\"$2\" \"$1\""));
        if signature {
            assert!(
                ours.contains(line),
                "{SCRIPT} lacks a line of scripts/install.sh's signature check: {line}"
            );
            shared += 1;
        }
    }
    assert_eq!(shared, 12, "the lines of scripts/install.sh's check");
    // No other download than through the one `curl` line, and none of an archive.
    assert_eq!(
        script
            .lines()
            .map(code)
            .filter(|l| l.contains("curl --"))
            .count(),
        1
    );
    let fetched: Vec<&str> = ours
        .iter()
        .filter_map(|l| l.strip_prefix("fetch \"$url/"))
        .collect();
    assert_eq!(
        fetched,
        [
            "SHA256SUMS\" \"$scratch/SHA256SUMS\"",
            "SHA256SUMS.sigstore.json\" \"$scratch/SHA256SUMS.sigstore.json\""
        ]
    );
}

/// A formula for each binary `scripts/dist.sh` archives, with a block for each of its targets but Windows, and a
/// description `brew audit` takes (its rules, read in Homebrew 7.0.21's `desc` check).
#[test]
fn the_formulae_cover_what_dist_sh_builds_but_windows() {
    let script = read(SCRIPT);
    let dist = read("scripts/dist.sh");
    let mut built: Vec<&str> = bash_array(&dist, "TARGETS")
        .into_iter()
        .filter(|t| !t.contains("-windows-"))
        .collect();
    built.sort_unstable();
    let platforms = bash_array(&script, "PLATFORMS");
    let mut targets: Vec<&str> = platforms
        .iter()
        .map(|p| p.rsplit(':').next().unwrap())
        .collect();
    targets.sort_unstable();
    assert_eq!(targets, built, "{SCRIPT}: PLATFORMS");
    for platform in &platforms {
        let fields: Vec<&str> = platform.split(':').collect();
        let system = if fields[2].ends_with("-apple-darwin") {
            "macos"
        } else {
            "linux"
        };
        let arch = if fields[2].starts_with("aarch64-") {
            "arm"
        } else {
            "intel"
        };
        assert_eq!(fields[..2], [system, arch], "{SCRIPT}: {platform}");
    }
    let binaries: Vec<&str> = bash_array(&dist, "BINS")
        .into_iter()
        .map(|b| b.split(':').next().unwrap())
        .collect();
    let written = formulae(&script);
    assert_eq!(
        written.iter().map(|f| f.0).collect::<Vec<_>>(),
        binaries,
        "{SCRIPT}: FORMULAE"
    );
    for &(binary, class, desc) in &written {
        // Homebrew names the class after the file: `persia-server.rb` holds `PersiaServer`.
        let named: String = binary
            .split('-')
            .map(|word| {
                let mut letters = word.chars();
                let first = letters.next().map(|c| c.to_ascii_uppercase());
                first.into_iter().chain(letters).collect::<String>()
            })
            .collect();
        assert_eq!(class, named);
        assert!(desc.len() <= 80, "{binary}: {} characters", desc.len());
        assert!(desc.starts_with(|c: char| c.is_ascii_uppercase()), "{desc}");
        assert!(!desc.ends_with('.') && desc.trim() == desc, "{desc}");
        let lower = desc.to_lowercase();
        for start in ["a ", "an ", "the ", "persia ", "persia-", "persiaserver"] {
            assert!(!lower.starts_with(start), "{binary}: {desc}");
        }
        assert!(!lower.contains("command line") && !lower.contains("commandline"));
    }
    // The server's description says what the binary is and stays true for a later release: it names no milestone
    // and does not call the server a placeholder, which only the binary of v0.1.0-alpha was (ROADMAP 13.0.4).
    assert!(
        written[1].2.contains("Server of Persia DB over gRPC")
            && !written[1].2.to_lowercase().contains("placeholder")
            && !written[1].2.contains('M'),
        "{SCRIPT}: persia-server's description"
    );
}

/// CI's `brew` job installs from the tap by the full name, requires the newest Release's version of the binary, and
/// audits both formulae, with no token in the step that runs them.
#[test]
fn ci_s_brew_job_installs_from_the_tap_and_audits_both_formulae() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    let (_, job) = all
        .iter()
        .find(|(name, _)| *name == "brew")
        .expect("ci.yml: the job `brew`");
    let text = job.join("\n");
    for needle in [
        "os: [macos-26, macos-26-intel, ubuntu-latest, ubuntu-24.04-arm]",
        "eval \"$(/home/linuxbrew/.linuxbrew/bin/brew shellenv)\"",
        "brew install tomiok/persia/persia",
        "said=\"$(\"$(brew --prefix)/bin/persia\" --version)\"",
        "if [ \"$said\" != \"persia ${tag#v}\" ]; then",
        "brew trust tomiok/persia",
        "brew audit --strict --online tomiok/persia/persia tomiok/persia/persia-server",
        "if: matrix.os != 'macos-26-intel'",
        "brew style tomiok/persia",
    ] {
        assert!(
            text.contains(needle),
            "ci.yml: the brew job lacks `{needle}`"
        );
    }
    let lines: Vec<&str> = job.iter().copied().map(code).collect();
    // The comparison fails the step: `exit 1` before the `fi` that closes it. The annotation alone would let the
    // job pass with another version installed.
    let check = lines
        .iter()
        .position(|l| l.trim() == "if [ \"$said\" != \"persia ${tag#v}\" ]; then")
        .expect("ci.yml: the brew job's version check");
    let closed = lines[check..]
        .iter()
        .position(|l| l.trim() == "fi")
        .expect("ci.yml: the end of the brew job's version check");
    assert!(
        lines[check..check + closed]
            .iter()
            .any(|l| l.trim() == "exit 1"),
        "ci.yml: the brew job's version check does not fail the step"
    );
    // The step that runs the tap's formulae is given no token: the job names one only in the step before it, which
    // reads the tag. Read over the whole job and in any case, so the job's `env`, an `env` written under the step's
    // `run`, and `secrets.GITHUB_TOKEN` or a `HOMEBREW_GITHUB_API_TOKEN` are refused too.
    let install = lines
        .iter()
        .position(|l| l.trim() == "brew install tomiok/persia/persia")
        .unwrap();
    let step = lines[..install]
        .iter()
        .rposition(|l| l.trim_start().starts_with("- "))
        .unwrap();
    let reads = lines[..step]
        .iter()
        .rposition(|l| l.trim_start().starts_with("- "))
        .expect("ci.yml: the brew job's step that reads the tag");
    let named = |l: &str| {
        let l = l.to_lowercase();
        l.contains("token") || l.contains("secrets.")
    };
    assert!(
        lines
            .iter()
            .enumerate()
            .all(|(at, l)| !named(l) || (reads..step).contains(&at)),
        "ci.yml: the brew job names a token outside the step that reads the tag"
    );
    assert!(
        lines[..step]
            .iter()
            .any(|l| l.trim() == "echo \"tag=$tag\" >> \"$GITHUB_ENV\""),
        "ci.yml: the brew job does not keep the tag for the step that installs"
    );
    // `brew style` builds shellcheck from source on the Intel Mac (a probe stopped it after 10 minutes, still
    // building cmake): one `brew style` line, in the step that leaves that runner out.
    let style = lines.iter().position(|l| l.contains("brew style")).unwrap();
    assert_eq!(lines.iter().filter(|l| l.contains("brew style")).count(), 1);
    let step = lines[..style]
        .iter()
        .rposition(|l| l.trim_start().starts_with("- "))
        .unwrap();
    assert!(
        lines[step..style]
            .iter()
            .any(|l| l.trim() == "if: matrix.os != 'macos-26-intel'"),
        "ci.yml: `brew style` runs on macos-26-intel"
    );
}

/// CI's `brew` job downloads `persia-server`'s archive against its formula's `sha256` (ROADMAP 10.5.49): a line of the
/// job, not of its comment, after the tap is trusted, since an untrusted formula is refused, and in a step with no
/// `if:` and no `continue-on-error:`, of a job with neither as its own key, so that it runs on each runner of the job
/// (the four on `main`; a pull request leaves `macos-26` out, ROADMAP 10.5.61, checked in `ci_macos.rs`; the style
/// step leaves the Intel Mac out) and its failure fails the job and the run.
#[test]
fn ci_s_brew_job_fetches_the_server_s_archive_on_every_runner() {
    let ci = read(".github/workflows/ci.yml");
    let all = jobs(&ci);
    let (_, job) = all
        .iter()
        .find(|(name, _)| *name == "brew")
        .expect("ci.yml: the job `brew`");
    let lines: Vec<&str> = job.iter().copied().map(code).collect();
    let trust = lines
        .iter()
        .position(|l| l.trim() == "brew trust tomiok/persia")
        .expect("ci.yml: the brew job trusts the tap");
    let fetch = trust
        + lines[trust..]
            .iter()
            .position(|l| l.trim() == "brew fetch tomiok/persia/persia-server")
            .expect("ci.yml: the brew job does not fetch persia-server after it trusts the tap");
    let fetch_step = lines[..fetch]
        .iter()
        .rposition(|l| l.trim_start().starts_with("- "))
        .expect("ci.yml: the step of the brew job that fetches persia-server");
    let fetch_end = lines[fetch..]
        .iter()
        .position(|l| l.trim_start().starts_with("- "))
        .map_or(lines.len(), |next| fetch + next);
    assert!(
        lines[fetch_step..fetch_end].iter().all(|l| {
            let key = l.trim_start().trim_start_matches("- ");
            !key.starts_with("if:") && !key.starts_with("continue-on-error:")
        }),
        "ci.yml: the step that fetches persia-server has an `if:` or a `continue-on-error:`"
    );
    // The job's own keys: an `if:` skips the job, and a `continue-on-error:` lets the run pass when the fetch fails.
    assert!(
        lines
            .iter()
            .all(|l| !l.starts_with("    if:") && !l.starts_with("    continue-on-error:")),
        "ci.yml: the brew job has an `if:` or a `continue-on-error:` of its own"
    );
}

/// The pages give the commands of the tap: the install by the full name, and the tap and the trust the short name
/// needs. `docs/releasing.md` also gives the checklist's step for the tap and the script's usage.
#[test]
fn the_pages_give_the_commands_of_the_tap() {
    for page in [
        "README.md",
        "website/src/content/docs/guide/getting-started.md",
        "docs/releasing.md",
    ] {
        let text = read(page);
        for needle in [
            "brew install tomiok/persia/persia",
            "brew tap tomiok/persia",
            "brew trust tomiok/persia",
        ] {
            assert!(text.contains(needle), "{page} does not give `{needle}`");
        }
    }
    // The checklist's step for the tap, and the script's own usage, where the page names them.
    let page = read("docs/releasing.md");
    for needle in [
        "gh workflow run update.yml -R tomiok/homebrew-persia -f tag=vX.Y.Z",
        "bash scripts/tap.sh <tag> <tap directory> [--no-signature]",
        "\n### Homebrew\n",
    ] {
        assert!(page.contains(needle), "docs/releasing.md lacks {needle:?}");
    }
    assert!(read(SCRIPT).contains(
        "\nUSAGE=\"usage: bash scripts/tap.sh <tag> <tap directory> [--no-signature]\"\n"
    ));
}

/// A `mv` that fails with `FAKE_MV_FAILS` set, after the copies it is asked to move were written: every move with
/// `1`, and with a file's name only the move to that file.
#[cfg(unix)]
const FAKE_MV: &str = r#"#!/bin/sh
case "${FAKE_MV_FAILS:-}" in
    "") ;;
    1) exit 1 ;;
    *)
        for argument in "$@"; do
            case "$argument" in
                */"$FAKE_MV_FAILS") exit 1 ;;
            esac
        done
        ;;
esac
exec /bin/mv "$@"
"#;

/// A cosign whose `version` fails, as a binary of another machine does.
#[cfg(unix)]
const BROKEN_COSIGN: &str = r#"#!/bin/sh
echo "cosign: cannot execute binary file" >&2
exit 126
"#;

/// A tree of its own for a copy of the script, with stand-ins for what it reaches outside: `bin/` holds `curl`
/// and `mv`, `cosign/` a cosign, `served/` the checksum file of a Release and its bundle as GitHub would serve them, and
/// `tap/` is the checkout of the tap it writes into.
#[cfg(unix)]
struct Tree {
    root: std::path::PathBuf,
}

#[cfg(unix)]
impl Tree {
    fn new(test: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("persia-xtask-tap-{test}-{}", std::process::id()));
        if root.exists() {
            std::fs::remove_dir_all(&root).unwrap();
        }
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        std::fs::create_dir_all(root.join("tap")).unwrap();
        executable(&root.join(SCRIPT), &read(SCRIPT));
        executable(&root.join("bin/curl"), FAKE_CURL);
        executable(&root.join("bin/mv"), FAKE_MV);
        executable(&root.join("cosign/cosign"), FAKE_COSIGN);
        let tree = Self { root };
        tree.serve(TAG, SUMS);
        tree
    }

    /// The directory of the files of the Release `tag`.
    fn release(&self, tag: &str) -> std::path::PathBuf {
        self.root.join(format!(
            "served/github.com/tomiok/persiaDB/releases/download/{tag}"
        ))
    }

    /// Serves `sums` as the `SHA256SUMS` of the Release `tag`, with a bundle signed for that tag.
    fn serve(&self, tag: &str, sums: &str) {
        self.sign(
            tag,
            sums,
            &format!(
                "https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/{tag}"
            ),
        );
    }

    /// Serves `sums` as the `SHA256SUMS` of the Release `tag`, with a bundle signed as `identity`.
    fn sign(&self, tag: &str, sums: &str, identity: &str) {
        let release = self.release(tag);
        std::fs::create_dir_all(&release).unwrap();
        let file = release.join("SHA256SUMS");
        std::fs::write(&file, sums).unwrap();
        let cksum = std::process::Command::new("sh")
            .arg("-c")
            .arg("cksum < \"$1\"")
            .arg("sh")
            .arg(&file)
            .output()
            .unwrap();
        std::fs::write(
            release.join("SHA256SUMS.sigstore.json"),
            format!(
                "{}|{identity}\n",
                String::from_utf8(cksum.stdout).unwrap().trim()
            ),
        )
        .unwrap();
    }

    /// Runs the script with `bash`, with or without cosign on the PATH: its exit code, standard output and standard
    /// error. Each run starts with an empty log of `curl` and cosign.
    fn run(
        &self,
        cosign: bool,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> (Option<i32>, String, String) {
        for log in ["log", "cosign"] {
            std::fs::remove_file(self.root.join("served").join(log)).ok();
        }
        let mut dirs = vec![self.root.join("bin").display().to_string()];
        if cosign {
            dirs.push(self.root.join("cosign").display().to_string());
        }
        dirs.push(std::env::var("PATH").unwrap());
        let out = std::process::Command::new("bash")
            .arg(self.root.join(SCRIPT))
            .args(args)
            .current_dir(&self.root)
            .env("PATH", dirs.join(":"))
            .env("FAKE_SERVED", self.root.join("served"))
            .env("TMPDIR", self.root.join("tmp"))
            .envs(env.iter().copied())
            .output()
            .unwrap();
        // Whatever happened, the run left no scratch directory behind, and no copy beside a formula's place.
        let left = std::fs::read_dir(self.root.join("tmp")).unwrap().count();
        assert_eq!(
            left, 0,
            "a run of {SCRIPT} {args:?} left its scratch directory"
        );
        assert!(
            self.held("tap/Formula").iter().all(|n| !n.starts_with('.')),
            "a run of {SCRIPT} {args:?} left a copy: {:?}",
            self.held("tap/Formula")
        );
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    /// The script for the tag `tag`, writing into `tap/`.
    fn write(&self, cosign: bool, tag: &str, more: &[&str]) -> (Option<i32>, String, String) {
        let mut args = vec![tag, "tap"];
        args.extend_from_slice(more);
        self.run(cosign, &args, &[])
    }

    /// The addresses `curl` was asked for in the last run, or the identities cosign was asked about.
    fn said(&self, log: &str) -> Vec<String> {
        std::fs::read_to_string(self.root.join("served").join(log))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The address of a file of the Release `tag`.
    fn url(tag: &str, name: &str) -> String {
        format!("https://github.com/tomiok/persiaDB/releases/download/{tag}/{name}")
    }

    /// What the directory `dir` of the tree holds, by name.
    fn held(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join(dir)).map_or_default(|d| {
            d.map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        });
        names.sort();
        names
    }

    /// The text of a file of the tap.
    fn formula(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join("tap/Formula").join(name)).unwrap()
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

/// For the `SHA256SUMS` of `v0.1.0-alpha` the script writes the two formulae the tap holds, and nothing else: it
/// asks for the checksum file and its bundle, and cosign for the identity of the release workflow on that tag.
#[cfg(unix)]
#[test]
fn the_formulae_of_the_first_release_are_held_byte_for_byte() {
    let tree = Tree::new("first");
    // A file of the tap that is not a formula stays as it is.
    std::fs::write(tree.root.join("tap/README.md"), "the tap\n").unwrap();
    for round in 0..2 {
        let (code, stdout, stderr) = tree.write(true, TAG, &[]);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{round}: {stdout}");
        assert_eq!(
            stdout,
            "tap.sh: the formulae of v0.1.0-alpha, from https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha\n\
             tap.sh: SHA256SUMS is signed by https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v0.1.0-alpha\n\
             tap.sh: wrote tap/Formula/persia.rb\n\
             tap.sh: wrote tap/Formula/persia-server.rb\n"
        );
        assert_eq!(tree.held("tap"), ["Formula", "README.md"]);
        assert_eq!(tree.held("tap/Formula"), ["persia-server.rb", "persia.rb"]);
        assert_eq!(tree.formula("persia.rb"), PERSIA);
        assert_eq!(tree.formula("persia-server.rb"), PERSIA_SERVER);
        assert_eq!(
            tree.said("log"),
            [
                Tree::url(TAG, "SHA256SUMS"),
                Tree::url(TAG, "SHA256SUMS.sigstore.json")
            ]
        );
        assert_eq!(
            tree.said("cosign"),
            [
                "https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v0.1.0-alpha"
            ]
        );
    }
    assert_eq!(
        std::fs::read_to_string(tree.root.join("tap/README.md")).unwrap(),
        "the tap\n"
    );
    // The held text is what Homebrew is given: no `version` line (its audit refuses one that repeats the address),
    // an address and a `sha256` for each of the four machines, and none of a Windows archive.
    for (formula, binary) in [(PERSIA, "persia"), (PERSIA_SERVER, "persia-server")] {
        assert!(!formula.contains("\n  version "), "{binary}");
        assert_eq!(formula.matches("\n      url \"").count(), 4);
        assert_eq!(formula.matches("\n      sha256 \"").count(), 4);
        assert!(!formula.contains("windows"));
        for line in SUMS.lines() {
            let (sum, archive) = line.split_once("  ").unwrap();
            let ours = archive.starts_with(&format!("{binary}-v")) && archive.ends_with(".tar.gz");
            let pair = format!(
                "      url \"{}\"\n      sha256 \"{sum}\"\n",
                Tree::url(TAG, archive)
            );
            assert_eq!(formula.contains(&pair), ours, "{binary}: {archive}");
            assert_eq!(formula.contains(sum), ours, "{binary}: {archive}");
        }
        assert!(formula.contains(&format!(
            "    assert_equal \"{binary} #{{version}}\\n\", shell_output(\"#{{bin}}/{binary} --version\")\n"
        )));
        assert!(formula.contains(&format!("    bin.install \"{binary}\"\n")));
    }
}

/// Another Release gives the same formulae with its own tag and its own sums: nothing of the first is written in
/// the script. A final version's tag has no suffix.
#[cfg(unix)]
#[test]
fn the_formulae_follow_the_tag_and_its_checksum_file() {
    use std::fmt::Write as _;
    let tree = Tree::new("next");
    let tag = "v1.20.3";
    let mut sums = String::new();
    let (mut persia, mut server) = (PERSIA.replace(TAG, tag), PERSIA_SERVER.replace(TAG, tag));
    for (at, line) in SUMS.lines().enumerate() {
        let (sum, archive) = line.split_once("  ").unwrap();
        let fresh = format!("{at:x}").repeat(64);
        writeln!(sums, "{fresh}  {}", archive.replace(TAG, tag)).unwrap();
        persia = persia.replace(sum, &fresh);
        server = server.replace(sum, &fresh);
    }
    tree.serve(tag, &sums);
    let (code, stdout, stderr) = tree.write(true, tag, &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(tree.formula("persia.rb"), persia);
    assert_eq!(tree.formula("persia-server.rb"), server);
    assert_eq!(
        tree.said("cosign"),
        ["https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v1.20.3"]
    );
    // The first Release again, over them, and after the flag: the argument order does not matter.
    let (code, _, stderr) = tree.run(true, &["--no-signature", TAG, "tap"], &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(tree.formula("persia.rb"), PERSIA);
    assert_eq!(tree.formula("persia-server.rb"), PERSIA_SERVER);
}

/// A checksum file signed as anything but the release workflow on that tag, or changed after it was signed, writes
/// no formula and leaves the tap's own as they were.
#[cfg(unix)]
#[test]
fn a_signature_that_does_not_verify_writes_nothing() {
    let tree = Tree::new("signature");
    let refused = |needle: &str| {
        let (code, stdout, stderr) = tree.write(true, TAG, &[]);
        assert_eq!(code, Some(1), "{stdout}{stderr}");
        assert!(stderr.starts_with("tap.sh: "), "{stderr}");
        assert!(stderr.contains(needle), "{stderr}");
        assert!(!stdout.contains("wrote"), "{stdout}");
        stderr
    };
    let unverified = "tap.sh: the signature of SHA256SUMS does not verify for https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v0.1.0-alpha, so no formula is written: ";
    // Signed by a dry run of a pull request, by the workflow on another tag, and by another repository's workflow.
    for identity in [
        "https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/pull/183/merge",
        "https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v0.1.0",
        "https://github.com/someone/persiaDB/.github/workflows/release.yml@refs/tags/v0.1.0-alpha",
    ] {
        tree.sign(TAG, SUMS, identity);
        refused(unverified);
        assert_eq!(tree.held("tap"), Vec::<String>::new(), "{identity}");
    }
    // With formulae in the tap already: a `SHA256SUMS` with one digit changed after it was signed leaves them alone.
    tree.serve(TAG, SUMS);
    assert_eq!(tree.write(true, TAG, &[]).0, Some(0));
    std::fs::write(tree.root.join("tap/Formula/persia.rb"), "as it was\n").unwrap();
    let changed = SUMS.replacen("5592b0a6", "6592b0a6", 1);
    assert_ne!(changed, SUMS);
    std::fs::write(tree.release(TAG).join("SHA256SUMS"), changed).unwrap();
    let stderr = refused(unverified);
    assert!(
        stderr.ends_with("Error: none of the signatures verify\n"),
        "{stderr}"
    );
    assert_eq!(tree.formula("persia.rb"), "as it was\n");
    assert_eq!(tree.formula("persia-server.rb"), PERSIA_SERVER);
    // The same file with `--no-signature`: the formula takes the changed digit, which is what the flag gives up.
    let (code, stdout, stderr) = tree.write(true, TAG, &["--no-signature"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(
        tree.formula("persia.rb"),
        PERSIA.replacen("5592b0a6", "6592b0a6", 1)
    );
    assert_eq!(tree.said("cosign"), Vec::<String>::new());
    // A Release that has no bundle, or no checksum file at all.
    std::fs::remove_file(tree.release(TAG).join("SHA256SUMS.sigstore.json")).unwrap();
    refused(
        "tap.sh: could not download https://github.com/tomiok/persiaDB/releases/download/v0.1.0-alpha/SHA256SUMS.sigstore.json\n",
    );
    let (code, _, stderr) = tree.write(true, "v0.2.0", &[]);
    assert_eq!(
        (code, stderr.as_str()),
        (
            Some(1),
            "tap.sh: could not download https://github.com/tomiok/persiaDB/releases/download/v0.2.0/SHA256SUMS\n"
        )
    );
}

/// Without cosign, with one older than the 3.1.3 the page asks for, or with one whose version it cannot read (or
/// whose `version` fails), it stops before downloading anything, unless `--no-signature` tells it to go on, which
/// it then says: run here with a cosign that is too old, and with none on a machine that has none of its own.
#[cfg(unix)]
#[test]
fn without_a_cosign_that_checks_the_identity_it_writes_only_when_told_to() {
    let tree = Tree::new("cosign");
    for (version, needle) in [
        (
            "v3.1.2",
            "tap.sh: cosign 3.1.2 is older than the 3.1.3 docs/releasing.md asks for",
        ),
        ("v3.0.9", "tap.sh: cosign 3.0.9 is older than the 3.1.3"),
        ("v2.9.9", "tap.sh: cosign 2.9.9 is older than the 3.1.3"),
        ("devel", "tap.sh: could not read the version of cosign"),
    ] {
        let (code, stdout, stderr) =
            tree.run(true, &[TAG, "tap"], &[("FAKE_COSIGN_VERSION", version)]);
        assert_eq!(
            (code, stdout.as_str()),
            (Some(1), ""),
            "{version}: {stderr}"
        );
        assert!(stderr.starts_with(needle), "{version}: {stderr}");
        assert!(stderr.contains("run again with --no-signature"), "{stderr}");
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{version}");
        assert_eq!(tree.held("tap"), Vec::<String>::new(), "{version}");
    }
    for version in ["v3.1.3", "3.1.6", "v3.2.0", "v4.0.0"] {
        let (code, _, stderr) = tree.run(true, &[TAG, "tap"], &[("FAKE_COSIGN_VERSION", version)]);
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{version}");
    }
    std::fs::remove_dir_all(tree.root.join("tap/Formula")).unwrap();
    // With the flag, a cosign too old to check the identity is not refused and verifies nothing: the script goes on.
    let old = [("FAKE_COSIGN_VERSION", "v3.1.2")];
    let (code, stdout, stderr) = tree.run(true, &[TAG, "tap", "--no-signature"], &old);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.contains("tap.sh: the signature is not checked (--no-signature)"),
        "{stdout}"
    );
    assert_eq!(tree.said("cosign"), Vec::<String>::new());
    assert_eq!(tree.said("log"), [Tree::url(TAG, "SHA256SUMS")]);
    assert_eq!(tree.formula("persia.rb"), PERSIA);
    std::fs::remove_dir_all(tree.root.join("tap/Formula")).unwrap();
    // A cosign whose `version` fails is refused with the message, not with a silent exit (the script runs with
    // `pipefail`).
    executable(&tree.root.join("cosign/cosign"), BROKEN_COSIGN);
    let (code, stdout, stderr) = tree.run(true, &[TAG, "tap"], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with("tap.sh: could not read the version of cosign")
            && stderr.contains("run again with --no-signature"),
        "{stderr}"
    );
    assert_eq!(tree.said("log"), Vec::<String>::new());
    assert_eq!(tree.held("tap"), Vec::<String>::new());
    executable(&tree.root.join("cosign/cosign"), FAKE_COSIGN);
    if cosign_installed() {
        eprintln!("skipped: this machine has a cosign of its own on the PATH");
        return;
    }
    let (code, stdout, stderr) = tree.write(false, TAG, &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with(
            "tap.sh: cosign is not installed, so the release's signature cannot be checked"
        ) && stderr.contains("run again with --no-signature"),
        "{stderr}"
    );
    assert_eq!(tree.said("log"), Vec::<String>::new());
    assert_eq!(tree.held("tap"), Vec::<String>::new());
    let (code, stdout, stderr) = tree.write(false, TAG, &["--no-signature"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.contains(
            "tap.sh: the signature is not checked (--no-signature): the formulae rest on the download of SHA256SUMS alone\n"
        ),
        "{stdout}"
    );
    assert_eq!(tree.said("log"), [Tree::url(TAG, "SHA256SUMS")]);
    assert_eq!(tree.formula("persia.rb"), PERSIA);
    assert_eq!(tree.formula("persia-server.rb"), PERSIA_SERVER);
}

/// A checksum file that does not have exactly one well-formed line for each of the eight archives writes neither
/// formula, whichever archive it is: the second formula's lines are read before the first formula is put in place.
#[cfg(unix)]
#[test]
fn a_checksum_file_without_one_line_for_each_archive_writes_nothing() {
    let tree = Tree::new("lines");
    let refused = |sums: &str, needle: &str| {
        tree.serve(TAG, sums);
        let (code, stdout, stderr) = tree.write(true, TAG, &[]);
        assert_eq!(code, Some(1), "{needle}: {stdout}{stderr}");
        assert_eq!(
            stderr,
            format!("tap.sh: SHA256SUMS of v0.1.0-alpha {needle}\n")
        );
        assert!(!stdout.contains("wrote"), "{stdout}");
        assert_eq!(tree.held("tap"), Vec::<String>::new(), "{needle}");
    };
    let mut named = 0;
    for line in SUMS.lines() {
        let (sum, archive) = line.split_once("  ").unwrap();
        let without = SUMS.replace(&format!("{line}\n"), "");
        if archive.contains("-windows-") {
            // A Windows archive is in no formula: its line is not asked for.
            tree.serve(TAG, &without);
            assert_eq!(tree.write(true, TAG, &[]).0, Some(0), "{archive}");
            std::fs::remove_dir_all(tree.root.join("tap/Formula")).unwrap();
            continue;
        }
        named += 1;
        refused(&without, &format!("has no line for {archive}"));
        refused(
            &format!("{SUMS}{line}\n"),
            &format!("has more than one line for {archive}"),
        );
        // A second line with another sum for the same archive is not a choice the script makes.
        refused(
            &format!("{SUMS}{}  {archive}\n", "0".repeat(64)),
            &format!("has more than one line for {archive}"),
        );
        assert_ne!(sum, "0".repeat(64));
    }
    assert_eq!(named, 8);
}

/// The forms of a line that is not `<64 lower-case hex digits>  <archive>` are not read as one.
#[cfg(unix)]
#[test]
fn a_line_that_is_not_a_checksum_line_is_not_read() {
    let tree = Tree::new("forms");
    let archive = "persia-server-v0.1.0-alpha-x86_64-unknown-linux-gnu.tar.gz";
    let sum = "3ebf06c126e1ebc5fd5116785e81840ff2a6ff0e996b5796f1acdb48c90dfd2e";
    let line = format!("{sum}  {archive}");
    assert!(SUMS.contains(&line));
    for other in [
        format!("{}  {archive}", sum.to_uppercase()),
        format!("{}  {archive}", sum.trim_start_matches('3')),
        format!("{sum}0  {archive}"),
        format!("{sum} {archive}"),
        format!("{sum} *{archive}"),
        format!("{sum}  ./{archive}"),
        format!("{sum}  {archive} "),
        format!("{sum}  {}", archive.replace(".tar.gz", "xtarxgz")),
        format!("{sum}\"; system(\"true\"); \"  {archive}"),
    ] {
        tree.serve(TAG, &SUMS.replace(&line, &other));
        let (code, stdout, stderr) = tree.write(true, TAG, &[]);
        assert_eq!(code, Some(1), "{other}: {stdout}");
        assert_eq!(
            stderr,
            format!("tap.sh: SHA256SUMS of v0.1.0-alpha has no line for {archive}\n"),
            "{other}"
        );
        assert_eq!(tree.held("tap"), Vec::<String>::new(), "{other}");
    }
}

/// A tag that is not `v` and a version, and arguments that are not the script's, stop before any download.
#[cfg(unix)]
#[test]
fn a_tag_that_is_no_release_s_or_a_bad_argument_downloads_nothing() {
    let tree = Tree::new("arguments");
    for tag in [
        "0.1.0-alpha",
        "v",
        "vX.Y.Z",
        "v1.2",
        "v1..2",
        "v.1.2.3",
        "v1.2.3/../../x",
        "v1.2.3 4",
        "v1.2.3\"; system(\"true\"); \"",
        "v1.2.3#{bin}",
        "main",
    ] {
        let (code, stdout, stderr) = tree.write(true, tag, &[]);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{tag}: {stderr}");
        assert_eq!(
            stderr,
            format!("tap.sh: not the tag of a release (vX.Y.Z): {tag}\n")
        );
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{tag}");
    }
    let usage = "usage: bash scripts/tap.sh <tag> <tap directory> [--no-signature]\n";
    for (args, said) in [
        (&[][..], ""),
        (&[TAG], ""),
        (&["--no-signature"], ""),
        (&[TAG, "tap", "more"], "tap.sh: unknown argument: more\n"),
        (&[TAG, "tap", "--tag"], "tap.sh: unknown argument: --tag\n"),
        (
            &["--version", TAG, "tap"],
            "tap.sh: unknown argument: --version\n",
        ),
    ] {
        let (code, stdout, stderr) = tree.run(true, args, &[]);
        assert_eq!((code, stdout.as_str()), (Some(2), ""), "{args:?}");
        assert_eq!(stderr, format!("{said}{usage}"), "{args:?}");
        assert_eq!(tree.said("log"), Vec::<String>::new(), "{args:?}");
    }
    let (code, stdout, stderr) = tree.run(true, &["--help"], &[]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (Some(0), usage, "")
    );
    // A tap directory that is not there is not made.
    let (code, stdout, stderr) = tree.run(true, &[TAG, "no-tap"], &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert_eq!(
        stderr,
        "tap.sh: no-tap is not a directory: give a checkout of the tap\n"
    );
    assert_eq!(tree.said("log"), Vec::<String>::new());
    assert!(!tree.root.join("no-tap").exists());
    assert_eq!(tree.held("tap"), Vec::<String>::new());
}

/// A formula that cannot be moved to its place leaves no copy beside it: the tap's own formulae are as they were
/// when it is the first, and when it is the second the first is the new one.
#[cfg(unix)]
#[test]
fn a_formula_that_cannot_be_put_in_place_leaves_no_copy() {
    let tree = Tree::new("move");
    let fails = [("FAKE_MV_FAILS", "1")];
    let (code, stdout, stderr) = tree.run(true, &[TAG, "tap"], &fails);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert_eq!(stderr, "tap.sh: could not put persia.rb at tap/Formula\n");
    assert!(!stdout.contains("wrote"), "{stdout}");
    // `Tree::run` has looked for a copy (`.persia.rb.<pid>`) already: the directory is there, and empty.
    assert_eq!(tree.held("tap"), ["Formula"]);
    assert_eq!(tree.held("tap/Formula"), Vec::<String>::new());
    // Over formulae that are there: they stay.
    assert_eq!(tree.write(true, TAG, &[]).0, Some(0));
    std::fs::write(tree.root.join("tap/Formula/persia.rb"), "as it was\n").unwrap();
    let (code, _, _) = tree.run(true, &[TAG, "tap"], &fails);
    assert_eq!(code, Some(1));
    assert_eq!(tree.held("tap/Formula"), ["persia-server.rb", "persia.rb"]);
    assert_eq!(tree.formula("persia.rb"), "as it was\n");
    assert_eq!(tree.formula("persia-server.rb"), PERSIA_SERVER);
    // The two moves are not one step, and the script's header says so: when the second fails, the first formula is
    // the new one, the second is as it was, no copy is left, and the script fails.
    let server = tree.root.join("tap/Formula/persia-server.rb");
    std::fs::write(&server, "as it was\n").unwrap();
    let second = [("FAKE_MV_FAILS", "persia-server.rb")];
    let (code, stdout, stderr) = tree.run(true, &[TAG, "tap"], &second);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert_eq!(
        stderr,
        "tap.sh: could not put persia-server.rb at tap/Formula\n"
    );
    assert!(
        stdout.ends_with("tap.sh: wrote tap/Formula/persia.rb\n"),
        "{stdout}"
    );
    assert_eq!(tree.held("tap/Formula"), ["persia-server.rb", "persia.rb"]);
    assert_eq!(tree.formula("persia.rb"), PERSIA);
    assert_eq!(tree.formula("persia-server.rb"), "as it was\n");
}
