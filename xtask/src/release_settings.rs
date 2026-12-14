//! `cargo xtask release-settings [--repo OWNER/NAME] [--check]`: the two repository settings that decide who may
//! make a release and what can happen to one afterwards (ROADMAP 10.5.23; `docs/releasing.md`, "Who may make a
//! release"; ADR-0077's amendment), as GitHub's API answers: the tag rulesets and immutable releases.
//!
//! **Read-only.** Every call is `gh api <path>`, a GET: the settings belong to the maintainer, who applies them
//! with the commands of the page, and no command, script or workflow of this repository changes one. Without
//! `--check` it prints what it read and passes; with `--check` it fails unless they are the decision: one ruleset
//! on `refs/tags/v*` that restricts creation, bypassed by the repository admin role alone, a second one that
//! restricts updates and deletions and blocks force pushes, bypassed by nobody, and immutable releases on.
//!
//! GitHub returns a ruleset's bypass list only to a token with admin access to the repository, and answers the
//! immutable-releases question with 404 to any other: the command is the maintainer's, run with their `gh`.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::github_setup::DEFAULT_REPO;

/// The refs a release tag is pushed to: every tag that starts with `v`. `*` does not cross `/` (GitHub matches with
/// `File.fnmatch` and `FNM_PATHNAME`), and the release workflow's own tag patterns are a subset.
const PATTERN: &str = "refs/tags/v*";
/// The rule of the ruleset that says who creates a release tag.
const CREATE: [&str; 1] = ["creation"];
/// The rules of the ruleset that keeps a release tag where it is: no push to an existing tag, no deletion, and no
/// force push (carried beside `update`, since GitHub does not document which of the two a moved tag falls under).
const KEEP: [&str; 3] = ["deletion", "non_fast_forward", "update"];
/// GitHub's id of the repository role "admin" in a bypass list. Its REST reference does not print the number: it
/// is the one GitHub's own repositories send, and the read-back (`current_user_can_bypass`) is what checks it. GitHub
/// answered this repository's admin with it on 2026-12-14 (`tests::ADMIN_ANSWERS`).
const ADMIN_ROLE: u64 = 5;
/// Where the decision is written, for the lines this command prints.
const PAGE: &str = "docs/releasing.md, \"Who may make a release\"";

/// One entry of a ruleset's bypass list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bypass {
    actor_type: String,
    actor_id: Option<u64>,
    mode: String,
}

/// A tag ruleset as `GET /repos/{owner}/{repo}/rulesets/{id}` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ruleset {
    id: u64,
    name: String,
    enforcement: String,
    include: Vec<String>,
    exclude: Vec<String>,
    /// Each rule's `type`, followed by its `parameters` when it has any (the decision's rules have none).
    rules: BTreeSet<String>,
    /// `None` when GitHub left the list out, which it does for a token without admin access.
    bypass: Option<Vec<Bypass>>,
    /// `current_user_can_bypass`: what GitHub says of the caller.
    caller: String,
}

/// Both settings, as read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Settings {
    immutable: bool,
    enforced_by_owner: bool,
    rulesets: Vec<Ruleset>,
}

fn text(value: &Value, key: &str, what: &str) -> Result<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .with_context(|| format!("{what}: no string `{key}` in GitHub's answer"))
}

fn flag(value: &Value, key: &str, what: &str) -> Result<bool> {
    value
        .get(key)
        .and_then(Value::as_bool)
        .with_context(|| format!("{what}: no boolean `{key}` in GitHub's answer"))
}

fn texts(value: &Value, key: &str, what: &str) -> Result<Vec<String>> {
    value
        .get(key)
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<Vec<String>>>()
        })
        .with_context(|| format!("{what}: no list of strings `{key}` in GitHub's answer"))
}

/// A rule as one string: its `type`, and its `parameters` after it when the rule has any.
fn rule(value: &Value, what: &str) -> Result<String> {
    let kind = text(value, "type", what)?;
    Ok(match value.get("parameters") {
        None | Some(Value::Null) => kind,
        Some(parameters) => format!("{kind} {parameters}"),
    })
}

fn bypass(value: &Value, what: &str) -> Result<Bypass> {
    let actor_id = match value.get("actor_id") {
        None | Some(Value::Null) => None,
        Some(id) => Some(
            id.as_u64()
                .with_context(|| format!("{what}: a bypass actor's `actor_id` is not a number"))?,
        ),
    };
    Ok(Bypass {
        actor_type: text(value, "actor_type", what)?,
        actor_id,
        mode: text(value, "bypass_mode", what)?,
    })
}

/// The ruleset in the answer of `GET /repos/{owner}/{repo}/rulesets/{id}`.
fn ruleset(value: &Value) -> Result<Ruleset> {
    let id = value
        .get("id")
        .and_then(Value::as_u64)
        .context("a ruleset without a numeric `id` in GitHub's answer")?;
    let what = format!("ruleset {id}");
    let target = text(value, "target", &what)?;
    if target != "tag" {
        bail!("{what}: its target is `{target}`, not `tag`");
    }
    let refs = value
        .get("conditions")
        .and_then(|conditions| conditions.get("ref_name"))
        .with_context(|| format!("{what}: no `conditions.ref_name` in GitHub's answer"))?;
    let rules = value
        .get("rules")
        .and_then(Value::as_array)
        .with_context(|| format!("{what}: no list `rules` in GitHub's answer"))?
        .iter()
        .map(|item| rule(item, &what))
        .collect::<Result<BTreeSet<String>>>()?;
    let bypass = match value.get("bypass_actors") {
        None | Some(Value::Null) => None,
        Some(actors) => Some(
            actors
                .as_array()
                .with_context(|| format!("{what}: `bypass_actors` is not a list"))?
                .iter()
                .map(|actor| bypass(actor, &what))
                .collect::<Result<Vec<Bypass>>>()?,
        ),
    };
    Ok(Ruleset {
        id,
        name: text(value, "name", &what)?,
        enforcement: text(value, "enforcement", &what)?,
        include: texts(refs, "include", &what)?,
        exclude: texts(refs, "exclude", &what)?,
        rules,
        bypass,
        caller: text(value, "current_user_can_bypass", &what)?,
    })
}

/// The ids in the answer of `GET /repos/{owner}/{repo}/rulesets?targets=tag`, which lists summaries only.
fn ruleset_ids(list: &Value) -> Result<Vec<u64>> {
    list.as_array()
        .context("the list of rulesets is not a list in GitHub's answer")?
        .iter()
        .map(|item| {
            item.get("id")
                .and_then(Value::as_u64)
                .context("a ruleset without a numeric `id` in GitHub's list")
        })
        .collect()
}

fn bypass_line(list: Option<&[Bypass]>) -> String {
    match list {
        None => "not returned (a token without admin access)".to_owned(),
        Some([]) => "nobody".to_owned(),
        Some(actors) => actors
            .iter()
            .map(|actor| match actor.actor_id {
                Some(id) => format!("{} {id} ({})", actor.actor_type, actor.mode),
                None => format!("{} ({})", actor.actor_type, actor.mode),
            })
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn refs_line(ruleset: &Ruleset) -> String {
    let include = if ruleset.include.is_empty() {
        "no ref".to_owned()
    } else {
        ruleset.include.join(", ")
    };
    if ruleset.exclude.is_empty() {
        include
    } else {
        format!("{include}, except {}", ruleset.exclude.join(", "))
    }
}

fn rules_line(ruleset: &Ruleset) -> String {
    if ruleset.rules.is_empty() {
        "none".to_owned()
    } else {
        ruleset
            .rules
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What the command prints: the settings as they are, one line each.
fn render(repo: &str, settings: &Settings) -> String {
    let mut out = format!("{repo}, as GitHub's API answers:\n");
    let owner = if settings.enforced_by_owner {
        " (enforced by the owner)"
    } else {
        ""
    };
    let state = if settings.immutable { "on" } else { "off" };
    let _ = writeln!(out, "immutable releases: {state}{owner}");
    if settings.rulesets.is_empty() {
        out.push_str("tag rulesets: none\n");
    }
    for ruleset in &settings.rulesets {
        let _ = writeln!(
            out,
            "tag ruleset {} \"{}\": {}, on {}; rules: {}; bypass: {}; the caller: {}",
            ruleset.id,
            ruleset.name,
            ruleset.enforcement,
            refs_line(ruleset),
            rules_line(ruleset),
            bypass_line(ruleset.bypass.as_deref()),
            ruleset.caller,
        );
    }
    out
}

fn set(rules: &[&str]) -> BTreeSet<String> {
    rules.iter().map(|rule| (*rule).to_owned()).collect()
}

/// How one ruleset differs from its part of the decision: it is active, on the pattern alone, with the bypass list
/// `bypass` and GitHub's word `caller` for the maintainer who asks.
fn ruleset_problems(ruleset: &Ruleset, bypass: &[Bypass], caller: &str, out: &mut Vec<String>) {
    let named = format!("tag ruleset {} \"{}\"", ruleset.id, ruleset.name);
    if ruleset.enforcement != "active" {
        out.push(format!(
            "{named} is `{}`, not `active`: it restricts nothing",
            ruleset.enforcement
        ));
    }
    if ruleset.include != [PATTERN] || !ruleset.exclude.is_empty() {
        out.push(format!(
            "{named} is on {}, not on `{PATTERN}` alone",
            refs_line(ruleset)
        ));
    }
    match &ruleset.bypass {
        None => out.push(format!(
            "{named}: GitHub did not return its bypass list, so this token has no admin access to the \
             repository and the list cannot be checked"
        )),
        Some(list) if list != bypass => out.push(format!(
            "{named}: its bypass list is {}, not {}",
            bypass_line(Some(list)),
            bypass_line(Some(bypass))
        )),
        Some(_) => {}
    }
    if ruleset.caller != caller {
        out.push(format!(
            "{named}: GitHub says the caller's bypass is `{}`, not `{caller}`",
            ruleset.caller
        ));
    }
}

/// How the settings differ from the decision, one sentence each; empty when they are the decision.
fn problems(settings: &Settings) -> Vec<String> {
    let mut out = Vec::new();
    if !settings.immutable {
        out.push(
            "immutable releases are off: the files and the tag of a published Release can be changed"
                .to_owned(),
        );
    }
    let admin = [Bypass {
        actor_type: "RepositoryRole".to_owned(),
        actor_id: Some(ADMIN_ROLE),
        mode: "always".to_owned(),
    }];
    let parts: [(&[&str], &[Bypass], &str, &str); 2] = [
        (
            &CREATE,
            &admin,
            "always",
            "restricts who creates a tag `v*`",
        ),
        (
            &KEEP,
            &[],
            "never",
            "keeps a tag `v*` from being moved or deleted",
        ),
    ];
    for (rules, bypass, caller, does) in parts {
        let rules = set(rules);
        let found: Vec<&Ruleset> = settings
            .rulesets
            .iter()
            .filter(|ruleset| ruleset.rules == rules)
            .collect();
        let list = rules.iter().map(String::as_str).collect::<Vec<_>>();
        match found.as_slice() {
            [] => out.push(format!(
                "no tag ruleset {does}: none has exactly the rules {}",
                list.join(", ")
            )),
            [one] => ruleset_problems(one, bypass, caller, &mut out),
            many => out.push(format!(
                "{} tag rulesets have exactly the rules {}: the decision names one",
                many.len(),
                list.join(", ")
            )),
        }
    }
    for ruleset in &settings.rulesets {
        if ruleset.rules != set(&CREATE) && ruleset.rules != set(&KEEP) {
            out.push(format!(
                "tag ruleset {} \"{}\" (rules: {}) is neither of the two the decision names",
                ruleset.id,
                ruleset.name,
                rules_line(ruleset)
            ));
        }
    }
    out
}

/// `OWNER/NAME`, of the characters GitHub allows in either: the value becomes part of an API path.
fn is_repo(repo: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// The arguments of the one way this command talks to GitHub. `gh api <path>` with nothing else is a GET: gh
/// sends another method only when it is given one, a field or a body.
fn get_args(path: &str) -> [&str; 2] {
    ["api", path]
}

/// Asks GitHub for `rest` of the repository `repo`: every path this command asks is under the repository.
fn get(gh: &OsStr, repo: &str, rest: &str) -> Result<Value> {
    let path = format!("repos/{repo}/{rest}");
    let path = path.as_str();
    let out = Command::new(gh).args(get_args(path)).output().context(
        "running gh, the GitHub CLI (it must be installed, and logged in with `gh auth login`)",
    )?;
    if !out.status.success() {
        bail!(
            "gh api {path} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    serde_json::from_slice(&out.stdout)
        .with_context(|| format!("gh api {path}: the answer is not JSON"))
}

/// Reads both settings of `repo` with the `gh` at `gh`.
fn read(gh: &OsStr, repo: &str) -> Result<Settings> {
    let immutable = get(gh, repo, "immutable-releases").context(
        "reading the immutable-releases setting (GitHub answers 404 to a token without admin access to the \
         repository; its REST reference also documents 404 where the setting is off, and the API answered 200 \
         with `enabled: false` there on 2026-12-13)",
    )?;
    // A repository holds at most 75 rulesets, so one page of 100 is all of them.
    let list = get(gh, repo, "rulesets?targets=tag&per_page=100")?;
    let rulesets = ruleset_ids(&list)?
        .into_iter()
        .map(|id| ruleset(&get(gh, repo, &format!("rulesets/{id}"))?))
        .collect::<Result<Vec<Ruleset>>>()?;
    Ok(Settings {
        immutable: flag(&immutable, "enabled", "immutable releases")?,
        enforced_by_owner: flag(&immutable, "enforced_by_owner", "immutable releases")?,
        rulesets,
    })
}

/// What a run prints on standard output and on standard error, and whether it passed.
fn report(repo: &str, settings: &Settings, check: bool) -> (String, String, bool) {
    let mut out = render(repo, settings);
    if !check {
        return (out, String::new(), true);
    }
    let problems = problems(settings);
    if problems.is_empty() {
        let _ = writeln!(out, "as decided ({PAGE})");
        return (out, String::new(), true);
    }
    let mut err = format!("not as decided ({PAGE}):\n");
    for problem in problems {
        let _ = writeln!(err, "- {problem}");
    }
    (out, err, false)
}

/// Entry point. Returns whether the command passed.
pub(crate) fn run(args: &[String]) -> Result<bool> {
    let (mut repo, mut check) = (DEFAULT_REPO.to_owned(), false);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--check" => check = true,
            "--repo" => repo.clone_from(it.next().context("--repo needs OWNER/NAME")?),
            other => bail!(
                "unknown argument {other} (usage: cargo xtask release-settings [--repo OWNER/NAME] [--check])"
            ),
        }
    }
    if !is_repo(&repo) {
        bail!("{repo} is not OWNER/NAME");
    }
    let settings = read(OsStr::new("gh"), &repo)?;
    let (out, err, passed) = report(&repo, &settings, check);
    print!("{out}");
    eprint!("{err}");
    Ok(passed)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The ruleset that says who creates a release tag, as GitHub answers its owner. The shape is the one GitHub
    /// returns for a public tag ruleset (read 2026-12-13), with the two fields only an admin's token gets.
    const CREATE_JSON: &str = r#"{
        "id": 101, "name": "release tags: who may create", "target": "tag",
        "source_type": "Repository", "source": "tomiok/persiaDB", "enforcement": "active",
        "conditions": {"ref_name": {"exclude": [], "include": ["refs/tags/v*"]}},
        "rules": [{"type": "creation"}],
        "bypass_actors": [{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}],
        "node_id": "RRS_x", "current_user_can_bypass": "always",
        "_links": {"self": {"href": "https://api.github.com/repos/tomiok/persiaDB/rulesets/101"}}
    }"#;

    /// The ruleset that keeps a release tag where it is. The order of its rules is not part of the decision: GitHub
    /// returned them for the real one in the order they were created (`ADMIN_ANSWERS`).
    const KEEP_JSON: &str = r#"{
        "id": 102, "name": "release tags: no move, no delete", "target": "tag",
        "source_type": "Repository", "source": "tomiok/persiaDB", "enforcement": "active",
        "conditions": {"ref_name": {"exclude": [], "include": ["refs/tags/v*"]}},
        "rules": [{"type": "deletion"}, {"type": "non_fast_forward"}, {"type": "update"}],
        "bypass_actors": [],
        "node_id": "RRS_y", "current_user_can_bypass": "never"
    }"#;

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    /// The decision, applied.
    fn decided() -> Settings {
        Settings {
            immutable: true,
            enforced_by_owner: false,
            rulesets: vec![
                ruleset(&json(CREATE_JSON)).unwrap(),
                ruleset(&json(KEEP_JSON)).unwrap(),
            ],
        }
    }

    /// What `problems` says of the rulesets a release page's commands would create: the bodies of the `POST`
    /// requests, with the two fields GitHub adds for the maintainer who reads them back.
    pub(crate) fn problems_of_bodies(bodies: &[&str]) -> Vec<String> {
        let rulesets = bodies
            .iter()
            .enumerate()
            .map(|(at, body)| {
                let mut value = json(body);
                let rules = ruleset_rules(&value);
                let fields = value.as_object_mut().unwrap();
                fields.insert("id".to_owned(), Value::from(at));
                let caller = if rules == set(&CREATE) {
                    "always"
                } else {
                    "never"
                };
                fields.insert("current_user_can_bypass".to_owned(), Value::from(caller));
                ruleset(&value).unwrap()
            })
            .collect();
        problems(&Settings {
            immutable: true,
            enforced_by_owner: false,
            rulesets,
        })
    }

    fn ruleset_rules(value: &Value) -> BTreeSet<String> {
        value["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| rule(item, "a body").unwrap())
            .collect()
    }

    /// `decided()` with one ruleset's JSON edited: `from` replaced by `to` in the text of ruleset `which`.
    fn with(which: usize, from: &str, to: &str) -> Settings {
        let mut sources = [CREATE_JSON.to_owned(), KEEP_JSON.to_owned()];
        assert!(sources[which].contains(from), "{from}");
        sources[which] = sources[which].replace(from, to);
        Settings {
            immutable: true,
            enforced_by_owner: false,
            rulesets: sources
                .iter()
                .map(|text| ruleset(&json(text)).unwrap())
                .collect(),
        }
    }

    #[test]
    fn the_decided_settings_pass_and_print_one_line_each() {
        let settings = decided();
        assert_eq!(problems(&settings), Vec::<String>::new());
        let (out, err, passed) = report("tomiok/persiaDB", &settings, true);
        assert!(passed);
        assert_eq!(err, "");
        assert_eq!(
            out,
            "tomiok/persiaDB, as GitHub's API answers:\n\
             immutable releases: on\n\
             tag ruleset 101 \"release tags: who may create\": active, on refs/tags/v*; rules: creation; \
             bypass: RepositoryRole 5 (always); the caller: always\n\
             tag ruleset 102 \"release tags: no move, no delete\": active, on refs/tags/v*; rules: deletion, \
             non_fast_forward, update; bypass: nobody; the caller: never\n\
             as decided (docs/releasing.md, \"Who may make a release\")\n"
        );
        // The order GitHub lists the two in is not part of the decision.
        let mut swapped = decided();
        swapped.rulesets.reverse();
        assert_eq!(problems(&swapped), Vec::<String>::new());
    }

    /// The repository as it was read on 2026-12-13, before the settings were applied: both answers verbatim.
    #[test]
    fn a_repository_without_the_settings_fails_the_check_and_still_prints_them() {
        let immutable = json(r#"{"enabled":false,"enforced_by_owner":false}"#);
        let settings = Settings {
            immutable: flag(&immutable, "enabled", "x").unwrap(),
            enforced_by_owner: flag(&immutable, "enforced_by_owner", "x").unwrap(),
            rulesets: vec![],
        };
        let shown = "tomiok/persiaDB, as GitHub's API answers:\nimmutable releases: off\ntag rulesets: none\n";
        assert_eq!(
            report("tomiok/persiaDB", &settings, false),
            (shown.to_owned(), String::new(), true)
        );
        let (out, err, passed) = report("tomiok/persiaDB", &settings, true);
        assert!(!passed);
        assert_eq!(out, shown);
        assert_eq!(
            err,
            "not as decided (docs/releasing.md, \"Who may make a release\"):\n\
             - immutable releases are off: the files and the tag of a published Release can be changed\n\
             - no tag ruleset restricts who creates a tag `v*`: none has exactly the rules creation\n\
             - no tag ruleset keeps a tag `v*` from being moved or deleted: none has exactly the rules deletion, \
             non_fast_forward, update\n"
        );
    }

    /// Each case is one problem, of the ruleset it edits: (ruleset, its text, the text GitHub would answer instead,
    /// what the problem says).
    fn one_problem(cases: &[(usize, &str, &str, &str)]) {
        for &(which, from, to, says) in cases {
            let found = problems(&with(which, from, to));
            assert_eq!(found.len(), 1, "{to}: {found:?}");
            assert!(found[0].contains(says), "{to}: {found:?}");
            let named = [
                "tag ruleset 101 \"release tags: who may create\"",
                "tag ruleset 102 \"release tags: no move, no delete\"",
            ];
            assert!(found[0].starts_with(named[which]), "{found:?}");
        }
    }

    #[test]
    fn each_way_the_settings_differ_from_the_decision_is_one_problem() {
        let mut off = decided();
        off.immutable = false;
        assert_eq!(problems(&off).len(), 1);
        assert!(problems(&off)[0].starts_with("immutable releases are off"));
        one_problem(&[
            (
                0,
                r#""enforcement": "active""#,
                r#""enforcement": "disabled""#,
                "is `disabled`, not `active`",
            ),
            (
                1,
                r#""enforcement": "active""#,
                r#""enforcement": "evaluate""#,
                "is `evaluate`, not `active`",
            ),
            (
                0,
                r#"["refs/tags/v*"]"#,
                r#"["refs/tags/v[0-9]*"]"#,
                "is on refs/tags/v[0-9]*, not on `refs/tags/v*` alone",
            ),
            (
                1,
                r#"["refs/tags/v*"]"#,
                r#"["~ALL"]"#,
                "is on ~ALL, not on",
            ),
            (
                1,
                r#"["refs/tags/v*"]"#,
                r#"["refs/tags/v*", "refs/tags/x"]"#,
                "is on refs/tags/v*, refs/tags/x, not on",
            ),
            (
                1,
                r#""exclude": []"#,
                r#""exclude": ["refs/tags/v0*"]"#,
                "is on refs/tags/v*, except refs/tags/v0*, not on",
            ),
            (
                0,
                r#""include": ["refs/tags/v*"]"#,
                r#""include": []"#,
                "is on no ref, not on",
            ),
        ]);
    }

    #[test]
    fn another_bypass_list_or_another_answer_for_the_caller_is_one_problem() {
        one_problem(&[
            // Nobody may create a release tag, the maintainer included.
            (
                0,
                r#"[{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}]"#,
                "[]",
                "its bypass list is nobody, not RepositoryRole 5 (always)",
            ),
            // The write role (4) may create one too.
            (
                0,
                r#"[{"actor_id": 5,"#,
                r#"[{"actor_id": 4, "actor_type": "RepositoryRole", "bypass_mode": "always"}, {"actor_id": 5,"#,
                "its bypass list is RepositoryRole 4 (always), RepositoryRole 5 (always), not RepositoryRole 5 (always)",
            ),
            (
                0,
                r#""bypass_mode": "always""#,
                r#""bypass_mode": "exempt""#,
                "its bypass list is RepositoryRole 5 (exempt), not",
            ),
            // The maintainer may move or delete a release tag.
            (
                1,
                r#""bypass_actors": []"#,
                r#""bypass_actors": [{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}]"#,
                "its bypass list is RepositoryRole 5 (always), not nobody",
            ),
            (
                1,
                r#""bypass_actors": []"#,
                r#""bypass_actors": [{"actor_id": null, "actor_type": "DeployKey", "bypass_mode": "always"}]"#,
                "its bypass list is DeployKey (always), not nobody",
            ),
            (
                0,
                r#""current_user_can_bypass": "always""#,
                r#""current_user_can_bypass": "never""#,
                "the caller's bypass is `never`, not `always`",
            ),
            (
                1,
                r#""current_user_can_bypass": "never""#,
                r#""current_user_can_bypass": "always""#,
                "the caller's bypass is `always`, not `never`",
            ),
        ]);
        // A token without admin access is not shown the list (GitHub leaves the key out, or sends null).
        for to in [r#""x": 0"#, r#""bypass_actors": null"#] {
            let found = problems(&with(1, r#""bypass_actors": []"#, to));
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(
                found[0].contains("did not return its bypass list"),
                "{found:?}"
            );
        }
    }

    #[test]
    fn a_ruleset_with_other_rules_is_not_the_decision() {
        // (ruleset, its rules instead, the problems)
        let cases: [(usize, &str, &str, &[&str]); 5] = [
            // One ruleset with all four rules, bypassed by the admin: the maintainer could move a tag.
            (
                0,
                r#"[{"type": "creation"}]"#,
                r#"[{"type": "creation"}, {"type": "update"}, {"type": "deletion"}, {"type": "non_fast_forward"}]"#,
                &[
                    "no tag ruleset restricts who creates a tag `v*`",
                    "(rules: creation, deletion, non_fast_forward, update) is neither of the two",
                ],
            ),
            // A tag could be deleted.
            (
                1,
                r#"{"type": "deletion"}, "#,
                "",
                &[
                    "no tag ruleset keeps a tag `v*` from being moved or deleted",
                    "(rules: non_fast_forward, update) is neither of the two",
                ],
            ),
            // A tag could be moved to a commit that descends from its own.
            (
                1,
                r#", {"type": "update"}"#,
                "",
                &[
                    "no tag ruleset keeps a tag `v*` from being moved or deleted",
                    "(rules: deletion, non_fast_forward) is neither of the two",
                ],
            ),
            (
                1,
                r#"{"type": "update"}"#,
                r#"{"type": "update", "parameters": {"update_allows_fetch_and_merge": true}}"#,
                &[
                    "no tag ruleset keeps a tag `v*` from being moved or deleted",
                    "non_fast_forward, update {\"update_allows_fetch_and_merge\":true}) is neither",
                ],
            ),
            (
                0,
                r#"[{"type": "creation"}]"#,
                "[]",
                &[
                    "no tag ruleset restricts who creates a tag `v*`",
                    "(rules: none) is neither of the two",
                ],
            ),
        ];
        for (which, from, to, say) in cases {
            let found = problems(&with(which, from, to));
            assert_eq!(found.len(), say.len(), "{to}: {found:?}");
            for (problem, says) in found.iter().zip(say) {
                assert!(problem.contains(says), "{to}: {found:?}");
            }
        }
        // `"parameters": null` is a rule without parameters.
        let null = with(
            0,
            r#"{"type": "creation"}"#,
            r#"{"type": "creation", "parameters": null}"#,
        );
        assert_eq!(problems(&null), Vec::<String>::new());
        // A third tag ruleset, and a second one with the rules of the first.
        let mut third = decided();
        let extra = KEEP_JSON.replace("102", "103").replace(
            r#"{"type": "deletion"}, "#,
            r#"{"type": "required_linear_history"}, "#,
        );
        third.rulesets.push(ruleset(&json(&extra)).unwrap());
        let found = problems(&third);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("tag ruleset 103 "), "{found:?}");
        let mut twice = decided();
        twice
            .rulesets
            .push(ruleset(&json(&CREATE_JSON.replace("101", "104"))).unwrap());
        let found = problems(&twice);
        assert_eq!(
            found,
            ["2 tag rulesets have exactly the rules creation: the decision names one"]
        );
    }

    /// Two tag rulesets of public repositories as GitHub answered an outsider's token on 2026-12-13, verbatim
    /// but for the `_links` and, in the second, `created_at` and `updated_at`: no `bypass_actors` key, and rules in
    /// GitHub's own order.
    #[test]
    fn a_ruleset_is_read_as_github_returns_it() {
        let cargo = ruleset(&json(
            r#"{"id":1162109,"name":"Only allow the release process to publish tags","target":"tag",
            "source_type":"Repository","source":"rust-lang/cargo","enforcement":"active",
            "conditions":{"ref_name":{"exclude":[],"include":["refs/tags/0.*"]}},
            "rules":[{"type":"deletion"},{"type":"non_fast_forward"},{"type":"creation"},{"type":"update"}],
            "node_id":"RRS_lACqUmVwb3NpdG9yec4BCdJxzgARu30","created_at":"2024-07-13T07:05:49.322-03:00",
            "updated_at":"2026-05-30T11:35:52.762-03:00","current_user_can_bypass":"never"}"#,
        ))
        .unwrap();
        assert_eq!(
            cargo,
            Ruleset {
                id: 1_162_109,
                name: "Only allow the release process to publish tags".to_owned(),
                enforcement: "active".to_owned(),
                include: vec!["refs/tags/0.*".to_owned()],
                exclude: vec![],
                rules: set(&["creation", "deletion", "non_fast_forward", "update"]),
                bypass: None,
                caller: "never".to_owned(),
            }
        );
        let uv = ruleset(&json(
            r#"{"id":14390475,"name":"tags-are-immutable","target":"tag","source_type":"Organization",
            "source":"astral-sh","enforcement":"active",
            "conditions":{"ref_name":{"exclude":[],"include":["~ALL"]}},
            "rules":[{"type":"deletion"},{"type":"non_fast_forward"},{"type":"update"}],
            "node_id":"RRS_lACkVXNlcs4G6XPXzgDblMs","current_user_can_bypass":"never"}"#,
        ))
        .unwrap();
        assert_eq!(uv.rules, set(&KEEP));
        let settings = Settings {
            immutable: true,
            enforced_by_owner: true,
            rulesets: vec![cargo, uv],
        };
        assert_eq!(
            render("o/n", &settings),
            "o/n, as GitHub's API answers:\n\
             immutable releases: on (enforced by the owner)\n\
             tag ruleset 1162109 \"Only allow the release process to publish tags\": active, on refs/tags/0.*; \
             rules: creation, deletion, non_fast_forward, update; bypass: not returned (a token without admin \
             access); the caller: never\n\
             tag ruleset 14390475 \"tags-are-immutable\": active, on ~ALL; rules: deletion, non_fast_forward, \
             update; bypass: not returned (a token without admin access); the caller: never\n"
        );
        let list =
            json(r#"[{"id":1162109,"name":"x","target":"tag","enforcement":"active"},{"id":7}]"#);
        assert_eq!(ruleset_ids(&list).unwrap(), [1_162_109, 7]);
    }

    #[test]
    fn an_answer_that_is_not_the_expected_shape_is_an_error_not_a_setting() {
        let cases = [
            (r#""id": 101, "#, "", "a ruleset without a numeric `id`"),
            (
                r#""id": 101"#,
                r#""id": "101""#,
                "a ruleset without a numeric `id`",
            ),
            (
                r#""target": "tag""#,
                r#""target": "branch""#,
                "ruleset 101: its target is `branch`, not `tag`",
            ),
            (r#""target": "tag","#, "", "ruleset 101: no string `target`"),
            (
                r#""enforcement": "active""#,
                r#""enforcement": true"#,
                "ruleset 101: no string `enforcement`",
            ),
            (
                r#""ref_name""#,
                r#""ref""#,
                "ruleset 101: no `conditions.ref_name`",
            ),
            (
                r#""include": ["refs/tags/v*"]"#,
                r#""include": "refs/tags/v*""#,
                "no list of strings `include`",
            ),
            (
                r#""include": ["refs/tags/v*"]"#,
                r#""include": [1]"#,
                "no list of strings `include`",
            ),
            (r#""exclude": [], "#, "", "no list of strings `exclude`"),
            (
                r#""rules": [{"type": "creation"}]"#,
                r#""rules": {}"#,
                "ruleset 101: no list `rules`",
            ),
            (
                r#"{"type": "creation"}"#,
                r#"{"kind": "creation"}"#,
                "ruleset 101: no string `type`",
            ),
            (
                r#""bypass_actors": [{"#,
                r#""bypass_actors": {"x": [{"#,
                "`bypass_actors` is not a list",
            ),
            (
                r#""actor_id": 5"#,
                r#""actor_id": "admin""#,
                "a bypass actor's `actor_id` is not a number",
            ),
            (
                r#""bypass_mode": "always""#,
                r#""mode": "always""#,
                "ruleset 101: no string `bypass_mode`",
            ),
            (
                r#""current_user_can_bypass": "always""#,
                r#""current_user_can_bypass": null"#,
                "no string `current_user_can_bypass`",
            ),
        ];
        for (from, to, says) in cases {
            assert!(CREATE_JSON.contains(from), "{from}");
            let mut text = CREATE_JSON.replace(from, to);
            if to.contains("{\"x\": [{") {
                text = text.replace(r#""always"}]"#, r#""always"}]}"#);
            }
            let error = format!("{:#}", ruleset(&json(&text)).unwrap_err());
            assert!(error.contains(says), "{to}: {error}");
        }
        for list in [r#"{"message":"Not Found"}"#, r#"[{"name":"x"}]"#, "[101]"] {
            assert!(ruleset_ids(&json(list)).is_err(), "{list}");
        }
        for answer in [
            r#"{"message":"Not Found","status":"404"}"#,
            r#"{"enabled":"true","enforced_by_owner":false}"#,
        ] {
            assert!(
                flag(&json(answer), "enabled", "immutable releases").is_err(),
                "{answer}"
            );
        }
    }

    #[test]
    fn only_an_owner_and_a_name_become_part_of_a_path() {
        for repo in ["tomiok/persiaDB", "rust-lang/cargo", "a.b/c_d-e.f"] {
            assert!(is_repo(repo), "{repo}");
        }
        for repo in [
            "", "persiaDB", "a/b/c", "a/", "/b", "a/..", "../b", "a/b?x=1", "a/b c", "a/b#",
            "a\\b/c",
        ] {
            assert!(!is_repo(repo), "{repo}");
        }
        let unknown = run(&["--apply".to_owned()]).unwrap_err().to_string();
        assert!(unknown.starts_with("unknown argument --apply"), "{unknown}");
        let bad = run(&["--repo".to_owned(), "a/b?c".to_owned()])
            .unwrap_err()
            .to_string();
        assert_eq!(bad, "a/b?c is not OWNER/NAME");
        assert!(run(&["--repo".to_owned()]).is_err());
    }

    /// The command changes nothing on GitHub: outside its tests, the one place it starts a program is `get`, with
    /// `api` and a path and nothing that makes `gh api` send another method than GET.
    #[test]
    fn the_command_only_reads() {
        assert_eq!(
            get_args("repos/o/n/rulesets"),
            ["api", "repos/o/n/rulesets"]
        );
        let source = include_str!("release_settings.rs");
        let code = source.split("\n#[cfg(test)]").next().unwrap();
        assert_eq!(code.matches("Command::new").count(), 1);
        assert_eq!(code.matches(".args(get_args(path))").count(), 1);
        assert_eq!(
            code.matches(".arg").count(),
            1,
            "another argument is given to gh"
        );
        // Every path it asks is under the repository it was given.
        assert_eq!(
            code.matches("let path = format!(\"repos/{repo}/{rest}\");")
                .count(),
            1
        );
    }

    /// A stand-in `gh` that answers from files named after the path it is asked, and writes down every call.
    #[cfg(unix)]
    fn stand_in(test: &str, answers: &[(&str, &str)]) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "persia-xtask-settings-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("answers")).unwrap();
        for (path, answer) in answers {
            std::fs::write(
                dir.join("answers").join(path.replace(['/', '?', '&'], "_")),
                answer,
            )
            .unwrap();
        }
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            "#!/bin/sh\n\
             here=\"$(dirname \"$0\")\"\n\
             echo \"$*\" >> \"$here/calls\"\n\
             [ \"$#\" = 2 ] && [ \"$1\" = api ] || { echo 'gh: not a plain GET' >&2; exit 2; }\n\
             file=\"$here/answers/$(printf '%s' \"$2\" | tr '/?&' '___')\"\n\
             [ -f \"$file\" ] || { echo 'gh: Not Found (HTTP 404)' >&2; exit 1; }\n\
             cat \"$file\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn the_settings_are_read_with_three_kinds_of_get_and_a_failing_gh_is_an_error() {
        let list = r#"[{"id":101,"name":"a","target":"tag"},{"id":102,"name":"b","target":"tag"}]"#;
        let dir = stand_in(
            "read",
            &[
                (
                    "repos/o/n/immutable-releases",
                    r#"{"enabled":true,"enforced_by_owner":false}"#,
                ),
                ("repos/o/n/rulesets?targets=tag&per_page=100", list),
                ("repos/o/n/rulesets/101", CREATE_JSON),
                ("repos/o/n/rulesets/102", KEEP_JSON),
            ],
        );
        let gh = dir.join("gh");
        assert_eq!(read(gh.as_os_str(), "o/n").unwrap(), decided());
        assert_eq!(
            std::fs::read_to_string(dir.join("calls")).unwrap(),
            "api repos/o/n/immutable-releases\n\
             api repos/o/n/rulesets?targets=tag&per_page=100\n\
             api repos/o/n/rulesets/101\n\
             api repos/o/n/rulesets/102\n"
        );
        // Another repository: the first question fails, as it does for a token without admin access.
        let error = format!("{:#}", read(gh.as_os_str(), "o/other").unwrap_err());
        assert!(
            error.starts_with("reading the immutable-releases setting"),
            "{error}"
        );
        assert!(
            error.ends_with(
                "gh api repos/o/other/immutable-releases failed: gh: Not Found (HTTP 404)"
            ),
            "{error}"
        );
        // A ruleset the list names and GitHub does not return, an answer that is not JSON, and no gh at all.
        std::fs::remove_file(dir.join("answers/repos_o_n_rulesets_102")).unwrap();
        let error = format!("{:#}", read(gh.as_os_str(), "o/n").unwrap_err());
        assert_eq!(
            error,
            "gh api repos/o/n/rulesets/102 failed: gh: Not Found (HTTP 404)"
        );
        std::fs::write(dir.join("answers/repos_o_n_rulesets_102"), "<html>").unwrap();
        let error = format!("{:#}", read(gh.as_os_str(), "o/n").unwrap_err());
        assert!(
            error.starts_with("gh api repos/o/n/rulesets/102: the answer is not JSON"),
            "{error}"
        );
        let error = format!(
            "{:#}",
            read(dir.join("no-gh").as_os_str(), "o/n").unwrap_err()
        );
        assert!(error.contains("running gh, the GitHub CLI"), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What GitHub answered the maintainer's `gh` login for this repository at 05:36 UTC on 2026-12-14, the day of
    /// `v0.1.0-alpha`, after the release, verbatim: the immutable-releases setting, the list of tag rulesets, and the
    /// two rulesets (path, answer). The maintainer's own capture that morning holds the two rulesets only, and they
    /// differ from these only in ruleset 29450440's `updated_at`, which switching it off and on again for the scratch
    /// tag moved.
    /// An admin gets `"bypass_actors": []` for a ruleset nobody bypasses, not a missing key as an outsider does.
    const ADMIN_ANSWERS: [(&str, &str); 4] = [
        (
            "repos/tomiok/persiaDB/immutable-releases",
            r#"{"enabled":true,"enforced_by_owner":false}"#,
        ),
        (
            "repos/tomiok/persiaDB/rulesets?targets=tag&per_page=100",
            r#"[{"id":29450440,"name":"release tags: no move, no delete","target":"tag","source_type":"Repository","source":"tomiok/persiaDB","enforcement":"active","node_id":"RRS_lACqUmVwb3NpdG9yec5UKO7JzgHBYMg","_links":{"self":{"href":"https://api.github.com/repos/tomiok/persiaDB/rulesets/29450440"},"html":{"href":"https://github.com/tomiok/persiaDB/rules/29450440"}},"created_at":"2026-12-14T01:26:15.160-03:00","updated_at":"2026-12-14T01:26:57.657-03:00"},{"id":29450439,"name":"release tags: who may create","target":"tag","source_type":"Repository","source":"tomiok/persiaDB","enforcement":"active","node_id":"RRS_lACqUmVwb3NpdG9yec5UKO7JzgHBYMc","_links":{"self":{"href":"https://api.github.com/repos/tomiok/persiaDB/rulesets/29450439"},"html":{"href":"https://github.com/tomiok/persiaDB/rules/29450439"}},"created_at":"2026-12-14T01:26:14.569-03:00","updated_at":"2026-12-14T01:26:14.598-03:00"}]"#,
        ),
        (
            "repos/tomiok/persiaDB/rulesets/29450439",
            r#"{"id":29450439,"name":"release tags: who may create","target":"tag","source_type":"Repository","source":"tomiok/persiaDB","enforcement":"active","conditions":{"ref_name":{"exclude":[],"include":["refs/tags/v*"]}},"rules":[{"type":"creation"}],"node_id":"RRS_lACqUmVwb3NpdG9yec5UKO7JzgHBYMc","created_at":"2026-12-14T01:26:14.569-03:00","updated_at":"2026-12-14T01:26:14.598-03:00","bypass_actors":[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"always"}],"current_user_can_bypass":"always","_links":{"self":{"href":"https://api.github.com/repos/tomiok/persiaDB/rulesets/29450439"},"html":{"href":"https://github.com/tomiok/persiaDB/rules/29450439"}}}"#,
        ),
        (
            "repos/tomiok/persiaDB/rulesets/29450440",
            r#"{"id":29450440,"name":"release tags: no move, no delete","target":"tag","source_type":"Repository","source":"tomiok/persiaDB","enforcement":"active","conditions":{"ref_name":{"exclude":[],"include":["refs/tags/v*"]}},"rules":[{"type":"update"},{"type":"deletion"},{"type":"non_fast_forward"}],"node_id":"RRS_lACqUmVwb3NpdG9yec5UKO7JzgHBYMg","created_at":"2026-12-14T01:26:15.160-03:00","updated_at":"2026-12-14T01:26:57.657-03:00","bypass_actors":[],"current_user_can_bypass":"never","_links":{"self":{"href":"https://api.github.com/repos/tomiok/persiaDB/rulesets/29450440"},"html":{"href":"https://github.com/tomiok/persiaDB/rules/29450440"}}}"#,
        ),
    ];

    /// The settings as applied for the first release, parsed from GitHub's own answers as `read` parses them (no
    /// stand-in `gh` here: `read`'s own calls are the test above): they are the decision, and the check prints what
    /// `docs/releasing.md` ("The settings as they are") records for that day.
    #[test]
    fn the_settings_as_github_answered_its_admin_on_the_first_release_day_are_as_decided() {
        let answer = |path: &str| {
            let found = ADMIN_ANSWERS.iter().find(|(asked, _)| *asked == path);
            json(found.unwrap().1)
        };
        let immutable = answer("repos/tomiok/persiaDB/immutable-releases");
        let list = answer("repos/tomiok/persiaDB/rulesets?targets=tag&per_page=100");
        let settings = Settings {
            immutable: flag(&immutable, "enabled", "immutable releases").unwrap(),
            enforced_by_owner: flag(&immutable, "enforced_by_owner", "immutable releases").unwrap(),
            rulesets: ruleset_ids(&list)
                .unwrap()
                .into_iter()
                .map(|id| {
                    ruleset(&answer(&format!("repos/tomiok/persiaDB/rulesets/{id}"))).unwrap()
                })
                .collect(),
        };
        assert_eq!(settings.rulesets[0].bypass, Some(vec![]));
        let (out, err, passed) = report("tomiok/persiaDB", &settings, true);
        assert_eq!(err, "");
        assert!(passed);
        assert_eq!(out, FIRST_RELEASE_DAY);
    }

    /// What `cargo xtask release-settings --check` printed for this repository on 2026-12-14, the day of
    /// `v0.1.0-alpha`: the test above prints it from `ADMIN_ANSWERS`, and `docs/releasing.md` records it.
    pub(crate) const FIRST_RELEASE_DAY: &str = "tomiok/persiaDB, as GitHub's API answers:\n\
             immutable releases: on\n\
             tag ruleset 29450440 \"release tags: no move, no delete\": active, on refs/tags/v*; rules: deletion, \
             non_fast_forward, update; bypass: nobody; the caller: never\n\
             tag ruleset 29450439 \"release tags: who may create\": active, on refs/tags/v*; rules: creation; \
             bypass: RepositoryRole 5 (always); the caller: always\n\
             as decided (docs/releasing.md, \"Who may make a release\")\n";
}
