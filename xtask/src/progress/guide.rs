//! The guide's milestone status, regenerated with `PROGRESS.md` so the two cannot disagree (ROADMAP 10.5.36).
//!
//! `docs/guide.md` is prose with the status woven in, so it carries no markers: each status is found at a fixed anchor
//! and only that text is rewritten, the rest of the guide byte for byte.
//!
//! - The Snapshot cell, the last of each `| **Mn** ...` row of the milestone table: `Done, 40/40`.
//! - The status sentence (`M0 to M7 and M9 are done; M8 is in progress; M11 to M13 are blocked`), at the start of
//!   the paragraph after `### What works today` and of the paragraph after the table.
//! - The status clause that opens each `### Mn — ...` section: `Done (40 of 40)`, `In progress (56 of 60)`,
//!   `Ready (0 of 25)`, or `Blocked on M11 (M2, M6 and M9 are done)`.
//!
//! An anchor that is missing or found more than once is an error, so a reworded guide fails instead of going stale.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};

use super::{Milestone, State, Status, is_mvp, milestone_number, milestone_state};

/// The guide's path, as error messages name it.
const GUIDE: &str = "docs/guide.md";

/// The heading whose paragraph opens with the status sentence.
const WORKS_TODAY: &str = "### What works today";

/// The states in the order the status sentence lists them, with the word it uses.
const SENTENCE_STATES: [(State, &str); 4] = [
    (State::Done, "done"),
    (State::Doing, "in progress"),
    (State::Ready, "ready"),
    (State::Blocked, "blocked"),
];

/// `["M1"]` -> `M1`; `["M1", "M2"]` -> `M1 and M2`; `["M1", "M2", "M3"]` -> `M1, M2 and M3`.
fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Runs of three or more consecutive milestones read as a range: M0..M7, M9 -> `M0 to M7`, `M9`.
fn ranges(keys: &[&str]) -> Vec<String> {
    let mut runs: Vec<Vec<&str>> = Vec::new();
    for key in keys {
        let follows = runs.last().and_then(|run| run.last()).is_some_and(|prev| {
            matches!(
                (milestone_number(prev), milestone_number(key)),
                (Some(a), Some(b)) if a.checked_add(1) == Some(b)
            )
        });
        match runs.last_mut() {
            Some(run) if follows => run.push(key),
            _ => runs.push(vec![key]),
        }
    }
    runs.into_iter()
        .flat_map(|run| match run.as_slice() {
            [first, .., last] if run.len() >= 3 => vec![format!("{first} to {last}")],
            _ => run.iter().map(|k| (*k).to_owned()).collect(),
        })
        .collect()
}

/// `M0 to M7 and M9 are done; M8, M10, M14 and M15 are in progress; M11 to M13 are blocked`.
fn sentence(states: &[(&Milestone, State)]) -> String {
    let mut clauses = Vec::new();
    for (state, word) in SENTENCE_STATES {
        let keys: Vec<&str> = states
            .iter()
            .filter(|(_, s)| *s == state)
            .map(|(ms, _)| ms.key.as_str())
            .collect();
        if keys.is_empty() {
            continue;
        }
        let items = ranges(&keys);
        let verb = if let [one] = items.as_slice()
            && !one.contains(" to ")
        {
            "is"
        } else {
            "are"
        };
        clauses.push(format!("{} {verb} {word}", join_and(&items)));
    }
    clauses.join("; ")
}

/// The length of the status sentence that `line` starts with: clauses `<milestones> is|are <state>`, joined by `; `.
fn sentence_len(line: &str) -> Option<usize> {
    let mut pos = 0;
    loop {
        let rest = line.get(pos..)?;
        if !rest.starts_with('M') {
            return None;
        }
        let end = SENTENCE_STATES
            .iter()
            .flat_map(|(_, word)| [format!(" is {word}"), format!(" are {word}")])
            .filter_map(|tail| rest.find(&tail).map(|at| at + tail.len()))
            .min()?;
        pos += end;
        match line.get(pos..) {
            Some(after) if after.starts_with("; ") => pos += 2,
            _ => return Some(pos),
        }
    }
}

/// `Done (40 of 40)`, `In progress (56 of 60)`, `Ready (0 of 25)`, or `Blocked on M11 (M2, M6 and M9 are done)`.
fn opening(ms: &Milestone, state: State, states: &BTreeMap<&str, State>) -> String {
    let (done, total) = (ms.count(Status::Done), ms.leaves.len());
    match state {
        State::Done => format!("Done ({done} of {total})"),
        State::Doing => format!("In progress ({done} of {total})"),
        State::Ready => format!("Ready ({done} of {total})"),
        State::Blocked => {
            let (finished, open): (Vec<String>, Vec<String>) = ms
                .deps
                .iter()
                .cloned()
                .partition(|d| states.get(d.as_str()) == Some(&State::Done));
            let mut out = format!("Blocked on {}", join_and(&open));
            if !finished.is_empty() {
                let verb = if finished.len() == 1 { "is" } else { "are" };
                out = format!("{out} ({} {verb} done)", join_and(&finished));
            }
            out
        }
    }
}

/// The length of the status clause that `line` opens with, whichever state it was written for.
fn opening_len(line: &str) -> Option<usize> {
    if ["Done (", "In progress (", "Ready ("]
        .iter()
        .any(|p| line.starts_with(p))
    {
        return line.find(')').map(|at| at + 1);
    }
    if line.starts_with("Blocked on ") {
        return line.find(['.', ':', ';']);
    }
    None
}

/// The index of the only line `matches` accepts.
fn only_line(lines: &[String], what: &str, matches: impl Fn(&str) -> bool) -> Result<usize> {
    let found: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| matches(l))
        .map(|(i, _)| i)
        .collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => bail!("{GUIDE}: {what} not found"),
        _ => bail!("{GUIDE}: {what} found {} times", found.len()),
    }
}

/// The first non-blank line after `at`.
fn next_text_line(lines: &[String], at: usize, what: &str) -> Result<usize> {
    lines
        .iter()
        .enumerate()
        .skip(at.saturating_add(1))
        .find(|(_, l)| !l.trim().is_empty())
        .map(|(i, _)| i)
        .with_context(|| format!("{GUIDE}: no paragraph after {what}"))
}

/// Replaces line `at` with what `rewrite` makes of it.
fn rewrite_line(
    lines: &mut [String],
    at: usize,
    rewrite: impl FnOnce(&str) -> Result<String>,
) -> Result<()> {
    let line = lines
        .get_mut(at)
        .with_context(|| format!("{GUIDE}: no line {at}"))?;
    *line = rewrite(line)?;
    Ok(())
}

/// `with`, then what follows the first `len` bytes of `line`.
fn replace_prefix(line: &str, len: Option<usize>, with: &str, what: &str) -> Result<String> {
    let tail = len
        .and_then(|len| line.get(len..))
        .with_context(|| format!("{GUIDE}: {what}"))?;
    Ok(format!("{with}{tail}"))
}

/// The table's Snapshot cell: `Done, 40/40`.
fn snapshot_cell(ms: &Milestone, state: State) -> String {
    let word = match state {
        State::Done => "Done",
        State::Doing => "In progress",
        State::Ready => "Ready",
        State::Blocked => "Blocked",
    };
    format!("{word}, {}/{}", ms.count(Status::Done), ms.leaves.len())
}

/// `row` with its last cell replaced by `cell`.
fn replace_last_cell(row: &str, cell: &str, key: &str) -> Result<String> {
    let (body, cr) = row
        .strip_suffix('\r')
        .map_or((row, ""), |body| (body, "\r"));
    let head = body
        .strip_suffix(" |")
        .and_then(|inner| inner.rfind(" | ").and_then(|at| inner.get(..at)))
        .with_context(|| format!("{GUIDE}: the table row of {key} has no Snapshot cell"))?;
    Ok(format!("{head} | {cell} |{cr}"))
}

/// `guide` with every milestone status regenerated from the ROADMAP.
pub(crate) fn apply(guide: &str, milestones: &[Milestone]) -> Result<String> {
    let by_key: BTreeMap<&str, &Milestone> =
        milestones.iter().map(|ms| (ms.key.as_str(), ms)).collect();
    let state_of: BTreeMap<&str, State> = milestones
        .iter()
        .map(|ms| (ms.key.as_str(), milestone_state(ms, &by_key, 0)))
        .collect();
    let mvp: Vec<(&Milestone, State)> = milestones
        .iter()
        .filter(|ms| is_mvp(ms))
        .map(|ms| (ms, milestone_state(ms, &by_key, 0)))
        .collect();
    // `split('\n')` keeps a final newline (and a `\r`) as they were.
    let mut lines: Vec<String> = guide.split('\n').map(str::to_owned).collect();

    let mut last_row = None;
    for &(ms, state) in &mvp {
        let row = format!("| **{}** ", ms.key);
        let at = only_line(&lines, &format!("the table row of {}", ms.key), |l| {
            l.starts_with(&row)
        })?;
        rewrite_line(&mut lines, at, |line| {
            replace_last_cell(line, &snapshot_cell(ms, state), &ms.key)
        })?;
        last_row = last_row.max(Some(at));

        let heading = format!("### {} — ", ms.key);
        let head = only_line(&lines, &format!("the section heading of {}", ms.key), |l| {
            l.starts_with(&heading)
        })?;
        let first = next_text_line(&lines, head, &heading)?;
        let what = format!(
            "the section of {} does not open with its status (Done/In progress/Ready (n of m), Blocked on ...)",
            ms.key
        );
        rewrite_line(&mut lines, first, |line| {
            replace_prefix(
                line,
                opening_len(line),
                &opening(ms, state, &state_of),
                &what,
            )
        })?;
    }

    let status = sentence(&mvp);
    let works = only_line(&lines, WORKS_TODAY, |l| l.trim_end() == WORKS_TODAY)?;
    let after_table = last_row.context("the ROADMAP has no MVP milestone")?;
    for (at, after) in [(works, WORKS_TODAY), (after_table, "the milestone table")] {
        let first = next_text_line(&lines, at, after)?;
        let what =
            format!("the paragraph after {after} does not open with the milestone status sentence");
        rewrite_line(&mut lines, first, |line| {
            replace_prefix(line, sentence_len(line), &status, &what)
        })?;
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::parse_roadmap;

    /// M0 done, M1 in progress, M2 ready, M3 blocked with one dep done, M4 blocked on two open deps, M16 post-MVP.
    const ROADMAP: &str = "\
# M0 — Bootstrap
Deps: none.
- [x] 0.1 Done
- [x] 0.2 Done

# M1 — Format (`persia-format`)
Deps: M0.
- [x] 1.1 Done
- [ ] 1.2 Todo

# M2 — Storage
Deps: M0.
- [ ] 2.1 Todo

# M3 — Server
Deps: M0, M1.
- [ ] 3.1 Todo

# M4 — Cloud
Deps: M2, M3.
- [ ] 4.1 Todo

# M16 — Later (target: v1.1)
Deps: M1.
- [ ] 16.1 Post
";

    /// A guide with every status stale, in each shape the real guide uses.
    const STALE: &str = "\
# Guide

### What works today

M0 is done; M1 to M4 are blocked (see [Roadmap](#roadmap)). What exists:

## Roadmap

| Milestone | Delivers | Depends on | Snapshot |
|---|---|---|---|
| **M0** Bootstrap | Workspace | — | In progress, 1/2 |
| **M1** Format | Encodings | M0 | Done, 2/2 |
| **M2** Storage | `Storage` | M0 | Blocked, 0/1 |
| **M3** Server | gRPC, HTTP | M0, M1 | Blocked, 0/9 |
| **M4** Cloud | S3 | M2, M3 | Ready, 0/1 |

M0 is done; M1 to M4 are blocked. The generated ready-next
list is in PROGRESS.md.

### M0 — Bootstrap

In progress (1 of 2): the workspace (a), CI.

### M1 — Format primitives

Done (2 of 2, 2026-12-17). Depends on M0. Pure functions.

### M2 — Storage

Blocked on M0. The `Storage` trait.

### M3 — Server

Blocked on M1. `persia.proto`.

### M4 — Cloud

In progress (3 of 4). S3 and GCS; the remote commit.
";

    /// `STALE` regenerated: only the statuses differ.
    const FRESH: &str = "\
# Guide

### What works today

M0 is done; M1 is in progress; M2 is ready; M3 and M4 are blocked (see [Roadmap](#roadmap)). What exists:

## Roadmap

| Milestone | Delivers | Depends on | Snapshot |
|---|---|---|---|
| **M0** Bootstrap | Workspace | — | Done, 2/2 |
| **M1** Format | Encodings | M0 | In progress, 1/2 |
| **M2** Storage | `Storage` | M0 | Ready, 0/1 |
| **M3** Server | gRPC, HTTP | M0, M1 | Blocked, 0/1 |
| **M4** Cloud | S3 | M2, M3 | Blocked, 0/1 |

M0 is done; M1 is in progress; M2 is ready; M3 and M4 are blocked. The generated ready-next
list is in PROGRESS.md.

### M0 — Bootstrap

Done (2 of 2): the workspace (a), CI.

### M1 — Format primitives

In progress (1 of 2). Depends on M0. Pure functions.

### M2 — Storage

Ready (0 of 1). The `Storage` trait.

### M3 — Server

Blocked on M1 (M0 is done). `persia.proto`.

### M4 — Cloud

Blocked on M2 and M3. S3 and GCS; the remote commit.
";

    #[test]
    fn rewrites_every_stale_status_and_keeps_the_rest() {
        let ms = parse_roadmap(ROADMAP).unwrap();
        let out = apply(STALE, &ms).unwrap();
        assert_eq!(out, FRESH);
        assert_eq!(
            apply(&out, &ms).unwrap(),
            out,
            "a second pass changes nothing"
        );
    }

    #[test]
    fn the_status_sentence_groups_runs_into_ranges() {
        let keys = ["M0", "M1", "M2", "M3", "M5", "M6", "M8", "M9", "M10"];
        assert_eq!(
            ranges(&keys),
            ["M0 to M3", "M5", "M6", "M8 to M10"].map(str::to_owned)
        );
        assert_eq!(
            sentence_len("M0 to M7 and M9 are done; M8 is in progress. Next"),
            Some(43)
        );
        assert_eq!(sentence_len("M0 is done (see"), Some(10));
        assert_eq!(sentence_len("Nothing is done"), None);
    }

    #[test]
    fn a_missing_or_repeated_anchor_is_an_error() {
        let ms = parse_roadmap(ROADMAP).unwrap();
        for (from, to) in [
            ("| **M2** Storage", "| M2 Storage"),
            ("### M3 — Server", "### Server"),
            ("### What works today", "### Today"),
            ("Blocked on M1. `persia", "Waits for M1. `persia"),
            (
                "M0 is done; M1 to M4 are blocked. The",
                "Several are done. The",
            ),
            (
                "M0 is done; M1 to M4 are blocked (see",
                "Several are done (see",
            ),
        ] {
            assert!(STALE.contains(from), "{from}");
            let broken = STALE.replacen(from, to, 1);
            assert!(apply(&broken, &ms).is_err(), "{from} -> {to}");
        }
        let twice = format!("{STALE}\n| **M0** Again | x | — | Done, 2/2 |\n");
        assert!(apply(&twice, &ms).is_err());
    }

    /// `--check` fails on a stale guide, `--record` rewrites it and nothing else in it, then `--check` passes.
    #[test]
    fn check_fails_on_a_stale_guide_until_record_rewrites_it() {
        let root = std::env::temp_dir().join(format!("xtask-guide-{}", std::process::id()));
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("ROADMAP.md"), ROADMAP).unwrap();
        let readme = [
            "<!-- BEGIN GENERATED progress:summary by `cargo xtask progress`. Do not edit by hand. -->",
            "<!-- END GENERATED progress:summary -->",
            "<!-- BEGIN GENERATED progress:milestones by `cargo xtask progress`. Do not edit by hand. -->",
            "<!-- END GENERATED progress:milestones -->",
        ]
        .join("\n");
        std::fs::write(root.join("README.md"), readme).unwrap();
        std::fs::write(root.join("docs/guide.md"), STALE).unwrap();
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let run = |a: &[&str]| crate::progress::run(&root, &args(a)).unwrap();

        assert!(run(&["--record", "--date", "2026-12-18"]));
        assert_eq!(
            std::fs::read_to_string(root.join("docs/guide.md")).unwrap(),
            FRESH
        );
        assert!(run(&["--check"]));
        // Each status alone, made stale again, fails the check.
        for (fresh, stale) in [
            ("| Done, 2/2 |", "| Done, 1/2 |"),
            ("M2 is ready; M3", "M2 is blocked; M3"),
            ("Blocked on M2 and M3.", "Blocked on M2."),
            ("Ready (0 of 1).", "Ready (0 of 2)."),
            ("Done (2 of 2):", "Done (1 of 2):"),
            ("In progress (1 of 2).", "In progress (0 of 2)."),
            ("M4 are blocked (see", "M4 are ready (see"),
        ] {
            assert!(FRESH.contains(fresh), "{fresh}");
            std::fs::write(root.join("docs/guide.md"), FRESH.replacen(fresh, stale, 1)).unwrap();
            assert!(!run(&["--check"]), "{stale}");
        }
        std::fs::write(root.join("docs/guide.md"), STALE).unwrap();
        assert!(!run(&["--check"]));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
