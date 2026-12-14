//! Who may make a release (ROADMAP 10.5.23; ADR-0077's amendment): `docs/releasing.md` and the command that reads
//! the repository's settings (`xtask/src/release_settings.rs`) state one decision, and nothing in the repository
//! changes a setting.

use std::path::{Path, PathBuf};

use crate::github_setup::DEFAULT_REPO;
use crate::release_settings::tests::{FIRST_RELEASE_DAY, problems_of_bodies};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The page's section "Who may make a release", up to the next heading of its level.
fn section(page: &str) -> &str {
    let (_, after) = page
        .split_once("\n### Who may make a release\n")
        .expect("docs/releasing.md has no section `### Who may make a release`");
    after.split("\n### ").next().unwrap()
}

/// The bodies of the page's `POST` requests: each follows `command` and ends at a line that is `JSON`.
fn bodies(section: &str, command: &str) -> Vec<String> {
    section
        .split(command)
        .skip(1)
        .map(|after| {
            assert!(
                after.lines().any(|line| line.trim() == "JSON"),
                "a request body without its closing `JSON` line"
            );
            let body: Vec<&str> = after
                .lines()
                .take_while(|line| line.trim() != "JSON")
                .collect();
            body.join("\n")
        })
        .collect()
}

/// The commands the page gives the maintainer create exactly the two rulesets `cargo xtask release-settings
/// --check` requires, so the page and the check cannot state two decisions.
#[test]
fn the_page_s_commands_create_the_rulesets_the_check_requires() {
    let page = read("docs/releasing.md");
    let section = section(&page);
    let post = format!("gh api --method POST repos/{DEFAULT_REPO}/rulesets --input - <<'JSON'\n");
    let bodies = bodies(section, &post);
    let bodies: Vec<&str> = bodies.iter().map(String::as_str).collect();
    assert_eq!(bodies.len(), 2, "the page creates two rulesets");
    assert_eq!(problems_of_bodies(&bodies), Vec::<String>::new());
    // Either ruleset alone, or one of them twice, is not the decision.
    assert_eq!(problems_of_bodies(&bodies[..1]).len(), 1);
    assert_eq!(problems_of_bodies(&bodies[1..]).len(), 1);
    assert_eq!(problems_of_bodies(&[bodies[0], bodies[0]]).len(), 2);
    for needle in [
        &format!("gh api --method PUT repos/{DEFAULT_REPO}/immutable-releases\n"),
        "cargo xtask release-settings --check\n",
        "`just release-settings`",
        "ROADMAP 10.5.23",
        "**The settings as they are**",
        "`current_user_can_bypass`",
        "git push origin :refs/tags/vprobe",
    ] {
        assert!(section.contains(needle), "the section lacks {needle:?}");
    }
    // The checklist reads the settings before a tag.
    let (_, step) = page.split_once("\n7. **Tag.**").expect("step 7");
    let step = step.split("\n8. **").next().unwrap();
    assert!(
        step.contains("`cargo xtask release-settings --check` must pass"),
        "{step}"
    );
    assert!(step.contains("never with `--cleanup-tag`"), "{step}");
}

/// "The settings as they are" records, in a `text` block, what the check printed on the day of the first release:
/// the lines the check prints from GitHub's answers of that day (`release_settings::tests::ADMIN_ANSWERS`).
#[test]
fn the_page_records_what_the_check_printed_on_the_first_release_day() {
    let page = read("docs/releasing.md");
    let section = section(&page);
    let (_, after) = section
        .split_once("**The settings as they are**")
        .expect("the section lacks **The settings as they are**");
    let (_, block) = after
        .split_once("```text\n")
        .expect("no `text` block after **The settings as they are**");
    let (block, _) = block.split_once("```").expect("an unclosed block");
    let lines: String = block
        .lines()
        .map(|line| format!("{}\n", line.trim_start()))
        .collect();
    let lines = lines
        .trim_end_matches(|c: char| c.is_whitespace())
        .to_owned()
        + "\n";
    assert_eq!(lines, FIRST_RELEASE_DAY);
}

/// The scratch tag of the page is held by the rulesets and starts no workflow: it matches `v*` and none of the
/// release workflow's tag patterns, which all begin `v[0-9]`.
#[test]
fn the_scratch_tag_matches_the_rulesets_and_not_the_release_workflow() {
    let workflow = read(".github/workflows/release.yml");
    let (_, tags) = workflow
        .split_once("\n    tags:\n")
        .expect("the tag patterns");
    let patterns: Vec<&str> = tags
        .lines()
        .take_while(|line| line.starts_with("      - "))
        .map(|line| line.trim_start_matches("      - ").trim_matches('\''))
        .collect();
    assert_eq!(patterns.len(), 2, "{patterns:?}");
    for pattern in patterns {
        assert!(pattern.starts_with("v[0-9]+."), "{pattern}");
    }
    assert!(
        section(&read("docs/releasing.md")).contains("git tag vprobe && git push origin vprobe")
    );
}

/// The command is the one the repository's own name is given to, and the recipe, the usage and CLAUDE.md name it.
#[test]
fn the_command_reads_this_repository_and_is_named_where_commands_are() {
    let manifest: toml::Table = read("Cargo.toml").parse().unwrap();
    let repository = manifest["workspace"]["package"]["repository"]
        .as_str()
        .unwrap();
    assert_eq!(repository, format!("https://github.com/{DEFAULT_REPO}"));
    let justfile = read("justfile");
    assert!(
        justfile
            .contains("\nrelease-settings *args:\n    cargo xtask release-settings {{ args }}\n"),
        "the justfile has no `release-settings` recipe that runs the command"
    );
    assert!(read("xtask/src/main.rs").contains("\n  release-settings print the tag rulesets"));
    assert!(read("CLAUDE.md").contains("\njust release-settings [--check] "));
}

/// Settings are the maintainer's: no script and no workflow asks GitHub for either setting, to read it or to change
/// it, and the one command that does only reads (`release_settings::tests::the_command_only_reads`).
#[test]
fn no_script_and_no_workflow_touches_a_setting() {
    let mut seen = 0;
    for dir in [".github/workflows", "scripts"] {
        for entry in std::fs::read_dir(root().join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if !path.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for needle in ["immutable-releases", "/rulesets", "release-settings"] {
                assert!(
                    !text.contains(needle),
                    "{} names `{needle}`",
                    path.display()
                );
            }
            seen += 1;
        }
    }
    assert!(seen > 8, "{seen} files read");
    assert!(!read("justfile").contains("gh api"));
}
