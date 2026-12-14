//! The manual workflow that runs the macOS install paths against a published Release (ROADMAP 10.5.17; ADR-0076,
//! the second amendment of 2026-12-13): `.github/workflows/macos-install.yml` starts by hand only, reads only,
//! signs and publishes nothing, and runs the one command `docs/releasing.md` gives, on the two Macs the release
//! workflow's own job runs on, for the tag it was given.

use std::path::{Path, PathBuf};

const WORKFLOW: &str = ".github/workflows/macos-install.yml";
/// The command of `docs/releasing.md` (step 7), with the workflow's variables where the page writes the repository
/// and the tag.
const COMMAND: &str = "bash scripts/dist.sh macos-install \"https://github.com/$GITHUB_REPOSITORY/releases/download/$TAG\"";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The workflow without its comment lines, which say what it does not do in the words it must not contain.
fn code(workflow: &str) -> String {
    let lines: Vec<&str> = workflow
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    lines.join("\n") + "\n"
}

/// The lines of the block scalar that follows `key`, without their indentation.
fn block(code: &str, key: &str) -> String {
    let (before, after) = code.split_once(key).unwrap_or_else(|| panic!("no `{key}`"));
    let indent = " ".repeat(before.rsplit('\n').next().map_or(0, str::len) + 2);
    let lines: Vec<&str> = after
        .lines()
        .skip(1)
        .map_while(|line| line.strip_prefix(indent.as_str()))
        .collect();
    lines.join("\n") + "\n"
}

#[test]
fn the_workflow_starts_by_hand_reads_only_and_runs_the_page_s_command() {
    let code = code(&read(WORKFLOW));
    // Started by hand and by nothing else: no push, pull request or schedule runs it, so it never runs on a
    // branch's own copy of the script.
    let (_, on) = code.split_once("\non:\n").expect("no `on:`");
    let triggers: Vec<&str> = on
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with(' '))
        .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
        .collect();
    assert_eq!(triggers, ["  workflow_dispatch:"]);
    assert!(code.contains("\npermissions:\n  contents: read\n\njobs:\n"));
    assert_eq!(
        code.matches("permissions:").count(),
        1,
        "a job has permissions of its own"
    );
    for word in [
        "id-token",
        "write",
        "secrets",
        "cosign",
        "gh ",
        "cargo",
        "git push",
        "environment:",
        "pull_request",
        "upload-artifact",
    ] {
        assert!(!code.contains(word), "the workflow names `{word}`");
    }
    // One command of the script, the one the page gives, for the tag whose tree is checked out.
    assert_eq!(code.matches("scripts/dist.sh").count(), 1);
    assert!(code.contains(&format!("          {COMMAND}\n")));
    assert!(code.contains(
        "          ref: refs/tags/${{ inputs.tag }}\n          persist-credentials: false\n"
    ));
    assert!(code.contains("        env:\n          TAG: ${{ inputs.tag }}\n"));
    assert_eq!(
        code.matches("${{").count(),
        3,
        "an expression outside `runs-on`, `ref` and `env`"
    );
    // The two Macs of the release workflow's own `macos-install` job.
    let matrix = "        os: [macos-26, macos-26-intel]\n    runs-on: ${{ matrix.os }}\n";
    assert!(code.contains(matrix));
    assert!(read(".github/workflows/release.yml").contains(matrix));
    // The page names the workflow where it names the command.
    let page = read("docs/releasing.md");
    let on_page = COMMAND
        .replace("$GITHUB_REPOSITORY", "tomiok/persiaDB")
        .replace("$TAG", "vX.Y.Z")
        .replace('"', "");
    for needle in [
        on_page.as_str(),
        "`.github/workflows/macos-install.yml`",
        "gh workflow run macos-install.yml -f tag=vX.Y.Z",
    ] {
        assert!(page.contains(needle), "docs/releasing.md lacks {needle:?}");
    }
}

/// The step's own lines, run with a stand-in for the script: the address is the Release of the tag, and a tag
/// that is not the version of the tree it names runs nothing.
#[cfg(unix)]
#[test]
fn the_step_runs_the_script_for_the_tag_s_release_and_refuses_another_version() {
    use std::os::unix::fs::PermissionsExt;
    let step = block(&code(&read(WORKFLOW)), "run: |");
    assert!(step.ends_with(&format!("{COMMAND}\n")), "{step}");
    let dir =
        std::env::temp_dir().join(format!("persia-xtask-macos-release-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[workspace.package]\nversion = \"0.1.0-alpha\"\nrust-version = \"1.99.0\"\n",
    )
    .unwrap();
    let script = dir.join("scripts/dist.sh");
    std::fs::write(&script, "echo \"dist.sh $*\"\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    // GitHub runs a step without a `shell:` as `bash -e`.
    let run = |tag: &str| {
        let out = std::process::Command::new("bash")
            .args(["-e", "-c", &step])
            .current_dir(&dir)
            .env("TAG", tag)
            .env("GITHUB_REPOSITORY", "owner/name")
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    assert_eq!(
        run("v0.1.0-alpha"),
        (
            Some(0),
            "dist.sh macos-install https://github.com/owner/name/releases/download/v0.1.0-alpha\n"
                .to_owned(),
            String::new()
        )
    );
    for tag in ["v0.1.0", "v0.1.0-alpha.1", "0.1.0-alpha", ""] {
        let (code, stdout, stderr) = run(tag);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{tag}: {stderr}");
        assert_eq!(
            stderr,
            format!("the tag {tag} is not v0.1.0-alpha, the version of the Cargo.toml it holds\n")
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
