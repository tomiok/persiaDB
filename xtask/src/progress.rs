//! `cargo xtask progress`: generate `PROGRESS.md` from the leaf checkboxes in `ROADMAP.md`.
//!
//! ROADMAP.md is the single source of truth: leaves carry `[ ]` todo, `[~]` in progress or `[x]` done;
//! everything else (milestone state, graph, ready-next list) is derived. `docs/progress-history.csv` holds
//! one snapshot per day for the burn-up chart.
//!
//! `--record` upserts today's snapshot (UTC date, or `--date YYYY-MM-DD`); `--check` fails if `PROGRESS.md`
//! or the latest snapshot is stale (CI). The same run rewrites the progress blocks in `README.md` (`readme`)
//! and the milestone status in `docs/guide.md` (`guide`), and `--check` fails when they are stale too.
//!
//! The headline percentage, the burn-up, and `docs/progress-history.csv` count milestones M0–M15 only.
//! Those are the MVP and ship as v1.0. Later milestones render in their own section, so adding them does
//! not move that percentage.
//!
//! A leaf of an MVP milestone labelled with a later version (`(v1.1)`, `(v2.0)`, `(post-v1)`: right after its id,
//! or at the end of its text, before any "Done as: ..." remark) is post-MVP too: it counts with the post-MVP
//! leaves, is listed in their section, and does not hold its milestone, or the milestones depending on it, open.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

pub(crate) mod guide;
pub(crate) mod readme;

const READY_NEXT_LIMIT: usize = 15;
const COMMAND: &str = "cargo xtask progress";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Todo,
    Doing,
    Done,
}

impl Status {
    fn from_box(c: char) -> Option<Self> {
        match c {
            ' ' => Some(Self::Todo),
            '~' => Some(Self::Doing),
            'x' => Some(Self::Done),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Leaf {
    pub(crate) id: String,
    text: String,
    status: Status,
}

#[derive(Debug)]
pub(crate) struct Milestone {
    pub(crate) key: String,
    title: String,
    pub(crate) deps: Vec<String>,
    /// The leaves that make the milestone's state and counts.
    pub(crate) leaves: Vec<Leaf>,
    /// An MVP milestone's leaves labelled with a later version (`later_label`): post-MVP work filed under it.
    later: Vec<Leaf>,
}

impl Milestone {
    fn count(&self, status: Status) -> usize {
        self.leaves.iter().filter(|l| l.status == status).count()
    }

    /// "Schema, documents (`persia-engine::schema`)" -> "Schema, documents".
    /// A post-MVP heading keeps its version: "Embedded SDKs (target: v1.1)" -> "Embedded SDKs (v1.1)".
    pub(crate) fn short_title(&self) -> String {
        let (head, rest) = self
            .title
            .split_once(" (")
            .unwrap_or((self.title.as_str(), ""));
        let mut out = head.replace('"', "'");
        if let Some(target) = rest.strip_prefix("target:") {
            // Mermaid node labels are double-quoted, so a quote in the target would break the graph.
            let target = target
                .split(')')
                .next()
                .unwrap_or(target)
                .trim()
                .replace('"', "'");
            if !target.is_empty() {
                out.push_str(" (");
                out.push_str(&target);
                out.push(')');
            }
        }
        out
    }
}

/// M0–M15 are the MVP (v1.0). The headline percentage and the burn-up count only these.
const MVP_LAST: u32 = 15;

fn milestone_number(key: &str) -> Option<u32> {
    key.strip_prefix('M')?.parse().ok()
}

/// `true` for M0–M15. A key that is not `M` plus a number is not part of the MVP percentage.
fn is_mvp(ms: &Milestone) -> bool {
    milestone_number(&ms.key).is_some_and(|n| n <= MVP_LAST)
}

/// The version the MVP ships as: a leaf label above it is later work.
const MVP_VERSION: (u32, u32) = (1, 0);

/// `1`, `1.1`, `2.0.1` -> (major, minor); anything else (empty parts, non-digits) -> `None`.
fn parse_version(version: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let number = |i: usize| parts.get(i).map_or(Some(0), |p| p.parse::<u32>().ok());
    Some((number(0)?, number(1)?))
}

/// `true` for a version label after the MVP's: `v1.1`, `v2`, `v2.0.1`, `post-v1`, `post-v0.9` (after a version is
/// later whatever the version). `v1.0`, `v0.9`, `post-v`, `post-vx` and other text are not.
fn is_later_version(label: &str) -> bool {
    if let Some(version) = label.strip_prefix("post-v") {
        return parse_version(version).is_some();
    }
    label
        .strip_prefix('v')
        .and_then(parse_version)
        .is_some_and(|v| v > MVP_VERSION)
}

/// Whether a leaf's text carries a later version label: `(v1.1) Text`, or `Text (v1.1)` before an optional
/// ` Done as: ...` remark (appended when the leaf is ticked, so ticking it must not move it into the MVP); a `.` or
/// `;` after the label is allowed. A later label anywhere else before the remark (mid-text, after `[T]`, followed by
/// another remark, or sharing a parenthesis, such as `(v1.1, found in 6.1)` or `(ADR-0029; v1.1)`) is an error: classifying such a
/// leaf as MVP would change the counts silently. The "Done as:" remark itself may name later work freely.
fn later_label(text: &str) -> Result<bool, String> {
    fn label_of(s: &str) -> Option<&str> {
        s.strip_prefix('(')?.strip_suffix(')')
    }
    let leading = text.split_once(' ').map_or(text, |(head, _)| head);
    let body = text
        .split_once(" Done as:")
        .map_or(text, |(b, _)| b)
        .trim_end()
        .trim_end_matches(['.', ';']);
    let trailing = body
        .rsplit_once(" (")
        .and_then(|(_, tail)| tail.strip_suffix(')'));
    if label_of(leading).is_some_and(is_later_version) || trailing.is_some_and(is_later_version) {
        return Ok(true);
    }
    let misplaced = body.match_indices('(').find_map(|(i, _)| {
        let rest = body.get(i + 1..)?;
        let inside = rest.get(..rest.find(')')?)?;
        inside
            .split([',', ';'])
            .map(str::trim)
            .find(|p| is_later_version(p))
    });
    match misplaced {
        Some(label) => Err(format!(
            "version label ({label}) must stand alone in its parentheses, right after the id or ending the text (before any \"Done as:\")"
        )),
        None => Ok(false),
    }
}

/// Totals of the post-MVP work: the later milestones' leaves and the later-labelled leaves of MVP ones.
fn post_mvp_totals(milestones: &[Milestone]) -> (usize, usize, usize) {
    let (mut done, mut doing, mut total) = totals(milestones.iter().filter(|ms| !is_mvp(ms)));
    for leaf in milestones.iter().flat_map(|ms| &ms.later) {
        total += 1;
        match leaf.status {
            Status::Done => done += 1,
            Status::Doing => doing += 1,
            Status::Todo => {}
        }
    }
    (done, doing, total)
}

/// Milestone states. Icon + word always accompany the color (never color alone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Done,
    Doing,
    Ready,
    Blocked,
}

impl State {
    const ALL: [Self; 4] = [Self::Done, Self::Doing, Self::Ready, Self::Blocked];

    fn name(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Doing => "doing",
            Self::Ready => "ready",
            Self::Blocked => "blocked",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Done => "✅ done",
            Self::Doing => "🔨 in progress",
            Self::Ready => "▶️ ready",
            Self::Blocked => "⏳ blocked",
        }
    }

    fn style(self) -> &'static str {
        match self {
            Self::Done => "fill:#0ca30c,stroke:#0b0b0b,color:#0b0b0b",
            Self::Doing => "fill:#fab219,stroke:#0b0b0b,color:#0b0b0b",
            Self::Ready => "fill:#fcfcfb,stroke:#0b0b0b,stroke-width:2px,color:#0b0b0b",
            Self::Blocked => "fill:#e8e8e6,stroke:#9a9a96,stroke-dasharray:4 3,color:#52514e",
        }
    }
}

/// `# M5 — Segment writer & reader` -> ("M5", "Segment writer & reader").
fn parse_milestone(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("# M")?;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let title = rest.get(digits..)?.strip_prefix(" — ")?;
    (digits > 0 && !title.is_empty())
        .then(|| (line.get(2..3 + digits).unwrap_or_default(), title.trim()))
}

/// `- [x] 1.2.3 text` / `  - 1.2 text` -> (checkbox char, id, text). Ids need at least one dot.
fn parse_item(line: &str) -> Option<(Option<char>, &str, &str)> {
    let rest = line.trim_start().strip_prefix("- ")?;
    let (checkbox, rest) = match rest.strip_prefix('[') {
        Some(after) => {
            let mut chars = after.chars();
            let c = chars.next()?;
            let tail = chars.as_str().strip_prefix("] ")?;
            (Some(c), tail)
        }
        None => (None, rest),
    };
    let (id, text) = rest.split_once(' ')?;
    let parts: Vec<&str> = id.split('.').collect();
    let valid = parts.len() >= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    valid.then_some((checkbox, id, text))
}

/// `M1, M3 (Parallel with M2.)`, `M1–M14` -> milestone keys. Parenthesised remarks are hints, not deps.
pub(crate) fn parse_deps(raw: &str) -> Vec<String> {
    // Drop "(...)" remarks; an unclosed "(" keeps the rest as is.
    let mut text = String::new();
    let mut rest = raw;
    while let Some((before, after)) = rest.split_once('(') {
        let Some((_, after_close)) = after.split_once(')') else {
            break;
        };
        text.push_str(before);
        rest = after_close;
    }
    text.push_str(rest);

    let mut deps = Vec::new();
    let mut s = text.as_str();
    while let Some((_, after_m)) = s.split_once('M') {
        let (digits, tail) = split_digits(after_m);
        s = tail;
        if digits.is_empty() {
            continue;
        }
        // Optional range: `\s*[–-]\s*M\d+`. Tokens keep their text as written ("M01" stays "M01"), so
        // malformed keys surface as unknown dependencies instead of being normalized or dropped.
        let range_end = tail
            .trim_start()
            .strip_prefix(['–', '-'])
            .and_then(|r| r.trim_start().strip_prefix('M'))
            .map(split_digits)
            .filter(|(to, _)| !to.is_empty());
        match range_end {
            Some((to, after)) => {
                s = after;
                match (digits.parse::<u32>(), to.parse::<u32>()) {
                    (Ok(a), Ok(b)) => deps.extend((a..=b).map(|i| format!("M{i}"))),
                    _ => deps.extend([format!("M{digits}"), format!("M{to}")]),
                }
            }
            None => deps.push(format!("M{digits}")),
        }
    }
    deps
}

/// Splits a leading run of ASCII digits off `s`.
fn split_digits(s: &str) -> (&str, &str) {
    let n = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    s.split_at_checked(n).unwrap_or((s, ""))
}

/// Parses ROADMAP.md, reporting every structural problem at once.
pub(crate) fn parse_roadmap(text: &str) -> Result<Vec<Milestone>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let items: BTreeMap<usize, (Option<char>, &str, &str)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| parse_item(l).map(|item| (i + 1, item)))
        .collect();
    let ids: Vec<&str> = items.values().map(|(_, id, _)| *id).collect();
    let mut errors = Vec::new();

    let mut seen = BTreeSet::new();
    let dupes: BTreeSet<&str> = ids.iter().copied().filter(|id| !seen.insert(*id)).collect();
    if !dupes.is_empty() {
        errors.push(format!(
            "duplicate ids: {}",
            dupes.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    let mut milestones: Vec<Milestone> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let n = i + 1;
        if let Some((key, title)) = parse_milestone(line) {
            milestones.push(Milestone {
                key: key.to_owned(),
                title: title.to_owned(),
                deps: Vec::new(),
                leaves: Vec::new(),
                later: Vec::new(),
            });
        } else if let (Some(raw), Some(ms)) = (line.strip_prefix("Deps:"), milestones.last_mut()) {
            ms.deps = parse_deps(raw.trim_start());
        } else if let Some(&(checkbox, id, rest)) = items.get(&n) {
            let prefix = format!("{id}.");
            let is_leaf = !ids.iter().any(|o| o.starts_with(&prefix));
            let in_milestone = milestones
                .last()
                .is_some_and(|ms| id.split('.').next() == ms.key.get(1..));
            let status = checkbox.and_then(Status::from_box);
            match (in_milestone, is_leaf, checkbox) {
                (false, _, _) => {
                    errors.push(format!("line {n}: item {id} is outside its milestone"));
                }
                (true, true, None) => {
                    errors.push(format!("line {n}: leaf {id} has no status checkbox"));
                }
                (true, true, Some(c)) if status.is_none() => {
                    errors.push(format!("line {n}: leaf {id} has unknown status [{c}]"));
                }
                (true, false, Some(c)) => {
                    errors.push(format!(
                        "line {n}: {id} has children, so its status is derived; remove [{c}]"
                    ));
                }
                (true, true, Some(_)) => {
                    if let (Some(ms), Some(status)) = (milestones.last_mut(), status) {
                        let text = rest.trim().to_owned();
                        let later = if is_mvp(ms) {
                            later_label(&text).unwrap_or_else(|e| {
                                errors.push(format!("line {n}: leaf {id}: {e}"));
                                false
                            })
                        } else {
                            false
                        };
                        let list = if later { &mut ms.later } else { &mut ms.leaves };
                        list.push(Leaf {
                            id: id.to_owned(),
                            text,
                            status,
                        });
                    }
                }
                (true, false, None) => {}
            }
        }
    }

    let known: BTreeSet<&str> = milestones.iter().map(|ms| ms.key.as_str()).collect();
    for ms in &milestones {
        errors.extend(
            ms.deps
                .iter()
                .filter(|d| !known.contains(d.as_str()))
                .map(|d| format!("{}: unknown dependency {d}", ms.key)),
        );
    }
    if let Some(cycle) = dependency_cycle(&milestones) {
        errors.push(format!("dependency cycle: {}", cycle.join(" -> ")));
    }
    if !errors.is_empty() {
        bail!("ROADMAP.md is malformed:\n{}", errors.join("\n"));
    }
    Ok(milestones)
}

/// The first dependency cycle found (e.g. `["M0", "M1", "M0"]`), if any.
fn dependency_cycle(milestones: &[Milestone]) -> Option<Vec<String>> {
    fn visit<'a>(
        key: &'a str,
        by_key: &BTreeMap<&str, &'a Milestone>,
        path: &mut Vec<&'a str>,
        finished: &mut BTreeSet<&'a str>,
    ) -> Option<Vec<String>> {
        if let Some(start) = path.iter().position(|k| *k == key) {
            let mut cycle: Vec<String> = path.iter().skip(start).map(|k| (*k).to_owned()).collect();
            cycle.push(key.to_owned());
            return Some(cycle);
        }
        if finished.contains(key) {
            return None;
        }
        path.push(key);
        let found = by_key.get(key).and_then(|ms| {
            ms.deps
                .iter()
                .find_map(|d| visit(d, by_key, path, finished))
        });
        path.pop();
        finished.insert(key);
        found
    }
    let by_key: BTreeMap<&str, &Milestone> =
        milestones.iter().map(|ms| (ms.key.as_str(), ms)).collect();
    let mut finished = BTreeSet::new();
    milestones
        .iter()
        .find_map(|ms| visit(&ms.key, &by_key, &mut Vec::new(), &mut finished))
}

fn milestone_state(ms: &Milestone, by_key: &BTreeMap<&str, &Milestone>, depth: usize) -> State {
    let (total, done) = (ms.leaves.len(), ms.count(Status::Done));
    if total > 0 && done == total {
        return State::Done;
    }
    if done > 0 || ms.count(Status::Doing) > 0 {
        return State::Doing;
    }
    // A dependency cycle cannot be "done"; the depth bound keeps it from recursing forever.
    let deps_done = depth <= by_key.len()
        && ms.deps.iter().all(|d| {
            by_key
                .get(d.as_str())
                .is_some_and(|dep| milestone_state(dep, by_key, depth + 1) == State::Done)
        });
    // A milestone whose every leaf is labelled later has nothing left for the MVP: it is transparent in the chain,
    // done once its dependencies are, so it neither blocks its dependents nor opens them early.
    match (deps_done, total == 0 && !ms.later.is_empty()) {
        (true, true) => State::Done,
        (true, false) => State::Ready,
        (false, _) => State::Blocked,
    }
}

/// Drop edges implied by others (M15 depends on everything; draw only the direct ones).
fn reduced_edges(milestones: &[Milestone]) -> Vec<(String, String)> {
    let by_key: BTreeMap<&str, &Milestone> =
        milestones.iter().map(|ms| (ms.key.as_str(), ms)).collect();
    let mut edges = Vec::new();
    for ms in milestones {
        for dep in &ms.deps {
            if !reachable_without(&by_key, ms, dep).contains(dep.as_str()) {
                edges.push((dep.clone(), ms.key.clone()));
            }
        }
    }
    edges
}

/// Milestones reachable from `start` through its deps, ignoring the direct edge to `skip_direct`.
fn reachable_without<'a>(
    by_key: &BTreeMap<&str, &'a Milestone>,
    start: &'a Milestone,
    skip_direct: &str,
) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&'a str> = start
        .deps
        .iter()
        .map(String::as_str)
        .filter(|d| *d != skip_direct)
        .collect();
    while let Some(k) = stack.pop() {
        if seen.insert(k)
            && let Some(ms) = by_key.get(k)
        {
            stack.extend(ms.deps.iter().map(String::as_str));
        }
    }
    seen
}

/// `round(num / den)` with ties to even, exactly like Python's `round()` and `:.0f`.
fn div_round_half_even(num: usize, den: usize) -> usize {
    let (q, r) = (num / den, num % den);
    match (2 * r).cmp(&den) {
        std::cmp::Ordering::Greater => q + 1,
        std::cmp::Ordering::Equal => q + (q % 2),
        std::cmp::Ordering::Less => q,
    }
}

fn bar(done: usize, doing: usize, total: usize, width: usize) -> String {
    if total == 0 {
        return "░".repeat(width);
    }
    let full = div_round_half_even(width.saturating_mul(done), total).min(width);
    let half = (width - full).min(div_round_half_even(width.saturating_mul(doing), total));
    format!(
        "{}{}{}",
        "█".repeat(full),
        "▒".repeat(half),
        "░".repeat(width - full - half)
    )
}

fn pct(part: usize, total: usize) -> String {
    if total == 0 {
        "—".to_owned()
    } else {
        format!("{}%", div_round_half_even(part.saturating_mul(100), total))
    }
}

/// One row of `docs/progress-history.csv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    date: String,
    done: usize,
    in_progress: usize,
    total: usize,
}

const HISTORY_HEADER: &str = "date,done,in_progress,total";
const MAX_COUNT: usize = 1_000_000;

pub(crate) fn parse_history(text: &str) -> Result<Vec<Snapshot>> {
    let mut lines = text.lines();
    match lines.next() {
        None => return Ok(Vec::new()),
        Some(HISTORY_HEADER) => {}
        Some(other) => bail!("unexpected history header: {other}"),
    }
    lines
        .filter(|l| !l.is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            let [date, done, in_progress, total] = f.as_slice() else {
                bail!("docs/progress-history.csv: bad row {l:?}")
            };
            let count = |field: &str| -> Result<usize> {
                let n: usize = field.parse().with_context(|| {
                    format!("docs/progress-history.csv: bad count {field:?} in row {l:?}")
                })?;
                // Leaf counts are small; this keeps percentage math far from overflow.
                if n > MAX_COUNT {
                    bail!("docs/progress-history.csv: implausible count {n} in row {l:?}");
                }
                Ok(n)
            };
            Ok(Snapshot {
                date: (*date).to_owned(),
                done: count(done)?,
                in_progress: count(in_progress)?,
                total: count(total)?,
            })
        })
        .collect()
}

fn format_history(rows: &[Snapshot]) -> String {
    let mut out = format!("{HISTORY_HEADER}\n");
    for r in rows {
        let _ = writeln!(out, "{},{},{},{}", r.date, r.done, r.in_progress, r.total);
    }
    out
}

fn totals<'a>(milestones: impl IntoIterator<Item = &'a Milestone>) -> (usize, usize, usize) {
    let mut done = 0;
    let mut doing = 0;
    let mut total = 0;
    for ms in milestones {
        for leaf in &ms.leaves {
            total += 1;
            match leaf.status {
                Status::Done => done += 1,
                Status::Doing => doing += 1,
                Status::Todo => {}
            }
        }
    }
    (done, doing, total)
}

fn doing_lines(milestones: &[Milestone], want: impl Fn(&Milestone) -> bool) -> Vec<String> {
    milestones
        .iter()
        .filter(|ms| want(ms))
        .flat_map(|ms| {
            ms.leaves
                .iter()
                .filter(|leaf| leaf.status == Status::Doing)
                .map(move |leaf| format!("- `{}` {} ({})", leaf.id, leaf.text, ms.key))
        })
        .collect()
}

fn milestone_table_row(ms: &Milestone, state: State) -> String {
    let (d, g, t) = (
        ms.count(Status::Done),
        ms.count(Status::Doing),
        ms.leaves.len(),
    );
    let deps = if ms.deps.is_empty() {
        "—".to_owned()
    } else {
        ms.deps.join(", ")
    };
    format!(
        "| **{}** {} | {} | `{}` {} | {d} | {g} | {t} | {deps} |",
        ms.key,
        ms.short_title(),
        state.label(),
        bar(d, g, t, 20),
        pct(d, t)
    )
}

#[allow(clippy::too_many_lines)] // one linear template, easier to read in one piece
pub(crate) fn render(milestones: &[Milestone], history: &[Snapshot]) -> String {
    let by_key: BTreeMap<&str, &Milestone> =
        milestones.iter().map(|ms| (ms.key.as_str(), ms)).collect();
    let state: BTreeMap<&str, State> = milestones
        .iter()
        .map(|ms| (ms.key.as_str(), milestone_state(ms, &by_key, 0)))
        .collect();
    let state_of = |ms: &Milestone| {
        state
            .get(ms.key.as_str())
            .copied()
            .unwrap_or(State::Blocked)
    };
    let (done, doing, total) = totals(milestones.iter().filter(|ms| is_mvp(ms)));
    let (post_done, post_doing, post_total) = post_mvp_totals(milestones);
    let last = history
        .last()
        .map_or("never (run with --record)", |r| r.date.as_str());

    let mut out: Vec<String> = vec![
        format!("<!-- GENERATED by `{COMMAND}` from ROADMAP.md. Do not edit by hand. -->"),
        "# Persia DB — Progress".into(),
        String::new(),
        format!(
            "**{done}/{total} leaves done ({})** · {doing} in progress · `{}` · last snapshot: {last}",
            pct(done, total),
            bar(done, doing, total, 30)
        ),
        String::new(),
        "Status lives in [`ROADMAP.md`](./ROADMAP.md) checkboxes (`[ ]` todo · `[~]` in progress · `[x]` done).".into(),
        format!("After changing one, run `{COMMAND} --record`."),
        String::new(),
        "## Milestone graph".into(),
        String::new(),
        "Arrows point from a dependency to the milestone that needs it (implied edges omitted).".into(),
        State::ALL
            .iter()
            .map(|s| format!("{}{}", s.label(), if *s == State::Ready { " (deps done)" } else { "" }))
            .collect::<Vec<_>>()
            .join(" · "),
        String::new(),
        "```mermaid".into(),
        "flowchart LR".into(),
    ];
    if post_total > 0 {
        // Index 4 is the blank line under the headline; 5 is the status sentence.
        debug_assert!(out.get(4).is_some_and(String::is_empty));
        debug_assert!(out.get(5).is_some_and(|s| s.starts_with("Status lives")));
        out.insert(
            5,
            format!(
                "MVP (M0–M{MVP_LAST}): the counts above. Post-MVP: **{post_done}/{post_total} leaves done ({})** · {post_doing} in progress. Those leaves are not part of the percentage, the graph, the ready-next list, or the burn-up. In-progress ones are listed under Post-MVP.",
                pct(post_done, post_total)
            ),
        );
        out.insert(6, String::new());
    }
    let mvp_keys: BTreeSet<&str> = milestones
        .iter()
        .filter(|ms| is_mvp(ms))
        .map(|ms| ms.key.as_str())
        .collect();
    for ms in milestones.iter().filter(|ms| is_mvp(ms)) {
        let (d, t, s) = (ms.count(Status::Done), ms.leaves.len(), state_of(ms));
        out.push(format!(
            "  {}[\"{}<br/><b>{}</b> {}<br/>{d}/{t} · {}\"]:::{}",
            ms.key,
            s.label(),
            ms.key,
            ms.short_title(),
            pct(d, t),
            s.name()
        ));
    }
    out.extend(
        reduced_edges(milestones)
            .into_iter()
            .filter(|(a, b)| mvp_keys.contains(a.as_str()) && mvp_keys.contains(b.as_str()))
            .map(|(a, b)| format!("  {a} --> {b}")),
    );
    out.extend(
        State::ALL
            .iter()
            .map(|s| format!("  classDef {} {}", s.name(), s.style())),
    );
    out.extend(["```", "", "## Milestones", ""].map(String::from));
    out.push("| Milestone | State | Progress | Done | Doing | Leaves | Deps |".into());
    out.push("|---|---|---|--:|--:|--:|---|".into());
    for ms in milestones.iter().filter(|ms| is_mvp(ms)) {
        out.push(milestone_table_row(ms, state_of(ms)));
    }
    if post_total > 0 {
        out.extend(
            [
                "",
                "## Post-MVP",
                "",
                "Not included in the headline, the graph, the ready-next list, or the burn-up. In-progress leaves are listed here, not in the MVP list.",
                "",
                "| Milestone | State | Progress | Done | Doing | Leaves | Deps |",
                "|---|---|---|--:|--:|--:|---|",
            ]
            .map(String::from),
        );
        for ms in milestones.iter().filter(|ms| !is_mvp(ms)) {
            out.push(milestone_table_row(ms, state_of(ms)));
        }
        let later: Vec<(&Milestone, &Leaf)> = milestones
            .iter()
            .flat_map(|ms| ms.later.iter().map(move |leaf| (ms, leaf)))
            .collect();
        if !later.is_empty() {
            out.extend(
                [
                    "",
                    "### Later-version leaves in MVP milestones",
                    "",
                    "Labelled with a version after v1.0, so they count here and do not hold their milestone open.",
                    "",
                ]
                .map(String::from),
            );
            out.extend(later.iter().map(|(ms, leaf)| {
                let mark = match leaf.status {
                    Status::Todo => ' ',
                    Status::Doing => '~',
                    Status::Done => 'x',
                };
                format!("- [{mark}] `{}` {} ({})", leaf.id, leaf.text, ms.key)
            }));
        }
        out.extend(["", "### In progress (post-MVP)", ""].map(String::from));
        let mut post_doing_leaves = doing_lines(milestones, |ms| !is_mvp(ms));
        post_doing_leaves.extend(
            later
                .iter()
                .filter(|(_, leaf)| leaf.status == Status::Doing)
                .map(|(ms, leaf)| format!("- `{}` {} ({})", leaf.id, leaf.text, ms.key)),
        );
        if post_doing_leaves.is_empty() {
            out.push("_Nothing in progress._".into());
        }
        out.extend(post_doing_leaves);
        out.extend(["", "### Ready (post-MVP)", ""].map(String::from));
        let post_ready: Vec<String> = milestones
            .iter()
            .filter(|ms| !is_mvp(ms) && matches!(state_of(ms), State::Ready | State::Doing))
            .flat_map(|ms| {
                ms.leaves
                    .iter()
                    .filter(|l| l.status == Status::Todo)
                    .map(move |l| format!("- `{}` {} ({})", l.id, l.text, ms.key))
            })
            .collect();
        if post_ready.is_empty() {
            out.push("_Nothing ready._".into());
        }
        out.extend(post_ready.iter().take(READY_NEXT_LIMIT).cloned());
        if post_ready.len() > READY_NEXT_LIMIT {
            out.push(format!(
                "- … and {} more",
                post_ready.len() - READY_NEXT_LIMIT
            ));
        }
    }

    out.extend(
        [
            "",
            if post_total == 0 {
                "## In progress"
            } else {
                "## In progress (MVP)"
            },
            "",
        ]
        .map(String::from),
    );
    let doing_leaves = doing_lines(milestones, is_mvp);
    if doing_leaves.is_empty() {
        out.push("_Nothing in progress._".into());
    }
    out.extend(doing_leaves);

    out.push(String::new());
    out.push(if post_total == 0 {
        format!(
            "## Ready next (first {READY_NEXT_LIMIT} todo leaves whose milestone deps are done)"
        )
    } else {
        format!(
            "## Ready next (first {READY_NEXT_LIMIT} MVP todo leaves whose milestone deps are done)"
        )
    });
    out.push(String::new());
    let ready: Vec<String> = milestones
        .iter()
        .filter(|ms| is_mvp(ms) && matches!(state_of(ms), State::Ready | State::Doing))
        .flat_map(|ms| {
            ms.leaves
                .iter()
                .filter(|l| l.status == Status::Todo)
                .map(move |l| format!("- `{}` {} ({})", l.id, l.text, ms.key))
        })
        .collect();
    if ready.is_empty() {
        out.push("_Nothing ready._".into());
    }
    out.extend(ready.iter().take(READY_NEXT_LIMIT).cloned());
    if ready.len() > READY_NEXT_LIMIT {
        out.push(format!("- … and {} more", ready.len() - READY_NEXT_LIMIT));
    }

    out.extend(["", "## Burn-up", ""].map(String::from));
    if history.len() >= 2 {
        // A line needs two points; a single snapshot renders as an empty plot.
        let join =
            |f: fn(&Snapshot) -> String| history.iter().map(f).collect::<Vec<_>>().join(", ");
        let max_total = history.iter().map(|r| r.total).max().unwrap_or(0);
        out.push(if post_total == 0 {
            "Gray line: total leaves (scope). Blue line: leaves done.".to_owned()
        } else {
            "Gray line: total MVP leaves (M0–M15 scope). Blue line: MVP leaves done. Post-MVP leaves are not on this chart.".to_owned()
        });
        out.extend(
            [
                "",
                "```mermaid",
                "---",
                "config:",
                "  themeVariables:",
                "    xyChart:",
                "      plotColorPalette: \"#9a9a96, #2a78d6\"",
                "---",
                "xychart-beta",
            ]
            .map(String::from),
        );
        out.push(if post_total == 0 {
            "  title \"Leaves: scope vs done\"".to_owned()
        } else {
            "  title \"MVP leaves: scope vs done\"".to_owned()
        });
        out.push(format!(
            "  x-axis [{}]",
            join(|r| format!("\"{}\"", r.date))
        ));
        out.push(format!("  y-axis \"Leaves\" 0 --> {max_total}"));
        out.push(format!("  line [{}]", join(|r| r.total.to_string())));
        out.push(format!("  line [{}]", join(|r| r.done.to_string())));
        out.extend(["```", ""].map(String::from));
    } else if !history.is_empty() {
        out.push(
            "_The chart appears once there are two snapshots (one per day with `--record`)._"
                .into(),
        );
        out.push(String::new());
    }
    if history.is_empty() {
        out.push(format!("_No snapshots yet. Run `{COMMAND} --record`._"));
    } else {
        out.push("| Date | Done | In progress | Total | Done % |".into());
        out.push("|---|--:|--:|--:|--:|".into());
        out.extend(history.iter().map(|r| {
            format!(
                "| {} | {} | {} | {} | {} |",
                r.date,
                r.done,
                r.in_progress,
                r.total,
                pct(r.done, r.total)
            )
        }));
    }
    out.join("\n") + "\n"
}

/// Days since 1970-01-01 -> (year, month, day), proleptic Gregorian (H. Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn today_utc() -> Result<String> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("clock before 1970")?
        .as_secs();
    let days = i64::try_from(secs / 86_400).context("date out of range")?;
    let (y, m, d) = civil_from_days(days);
    Ok(format!("{y:04}-{m:02}-{d:02}"))
}

fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Where [`write_all`] stages `path` for this process: beside it, so the rename stays on one file system, and
/// named after the process, so two runs never write or rename each other's staged file.
fn staging(path: &Path) -> std::path::PathBuf {
    path.with_extension(format!("xtask-tmp.{}", std::process::id()))
}

/// Writes every output to a temporary file beside it, then renames them into place, so a failed write leaves the
/// generated files as they were (and in step with each other) instead of updating some of them. Each rename is
/// atomic; [`run`] holds the progress lock throughout, so another run never sees a mix of the two.
fn write_all(outputs: &[(std::path::PathBuf, String)]) -> Result<()> {
    let staged: Vec<(std::path::PathBuf, &std::path::PathBuf)> = outputs
        .iter()
        .map(|(path, text)| {
            let tmp = staging(path);
            std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
            Ok((tmp, path))
        })
        .collect::<Result<_>>()
        .inspect_err(|_| {
            for (path, _) in outputs {
                // Best effort: a staged file that cannot be removed is only clutter, and the error above is the
                // one to report.
                drop(std::fs::remove_file(staging(path)));
            }
        })?;
    for (tmp, path) in staged {
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    }
    Ok(())
}

/// Takes the exclusive lock that serializes progress runs on one checkout: a second run waits, then reads the
/// ROADMAP, history and README the first one wrote. The operating system releases it when the file closes, also if
/// the process dies.
fn lock(root: &Path) -> Result<std::fs::File> {
    let path = root.join("target").join("xtask-progress.lock");
    std::fs::create_dir_all(root.join("target")).context("creating target/")?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    file.lock()
        .with_context(|| format!("locking {}", path.display()))?;
    Ok(file)
}

/// Entry point. Returns whether the command passed.
pub(crate) fn run(root: &Path, args: &[String]) -> Result<bool> {
    let (mut record, mut check, mut date) = (false, false, None);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--record" => record = true,
            "--check" => check = true,
            "--date" => date = Some(it.next().context("--date needs YYYY-MM-DD")?.clone()),
            other => bail!(
                "unknown argument {other} (usage: {COMMAND} [--record [--date YYYY-MM-DD] | --check])"
            ),
        }
    }
    if record && check {
        bail!("--record and --check are mutually exclusive");
    }

    // Held until this run returns: reads, renders and writes happen with no other progress run in between.
    let _lock = lock(root)?;
    let roadmap = std::fs::read_to_string(root.join("ROADMAP.md")).context("reading ROADMAP.md")?;
    let milestones = parse_roadmap(&roadmap)?;
    let history_path = root.join("docs/progress-history.csv");
    let progress_path = root.join("PROGRESS.md");
    let mut history = match std::fs::read_to_string(&history_path) {
        Ok(text) => parse_history(&text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e).context("reading docs/progress-history.csv"),
    };
    let (done, doing, total) = totals(milestones.iter().filter(|ms| is_mvp(ms)));
    let (post_done, _post_doing, post_total) = post_mvp_totals(&milestones);

    if record {
        let date = match date {
            Some(d) if is_iso_date(&d) => d,
            Some(d) => bail!("--date must be YYYY-MM-DD, got {d}"),
            None => today_utc()?,
        };
        history.retain(|r| r.date != date);
        history.push(Snapshot {
            date,
            done,
            in_progress: doing,
            total,
        });
        history.sort_by(|a, b| a.date.cmp(&b.date));
    }

    // Render everything before writing anything, so a README without its markers fails with no file changed.
    let rendered = render(&milestones, &history);
    let readme_path = root.join("README.md");
    let readme_text = std::fs::read_to_string(&readme_path).context("reading README.md")?;
    let readme_rendered = readme::apply(&readme_text, &milestones, &history)?;
    let guide_path = root.join("docs/guide.md");
    let guide_text = std::fs::read_to_string(&guide_path).context("reading docs/guide.md")?;
    let guide_rendered = guide::apply(&guide_text, &milestones)?;
    if check {
        let mut stale = Vec::new();
        let current = history
            .last()
            .is_some_and(|r| (r.done, r.in_progress, r.total) == (done, doing, total));
        if !current {
            stale.push("docs/progress-history.csv has no snapshot matching the current ROADMAP");
        }
        if std::fs::read_to_string(&progress_path).ok().as_deref() != Some(rendered.as_str()) {
            stale.push("PROGRESS.md is out of date");
        }
        if readme_rendered != readme_text {
            stale.push("README.md's progress blocks are out of date");
        }
        if guide_rendered != guide_text {
            stale.push("docs/guide.md's milestone status is out of date");
        }
        if !stale.is_empty() {
            eprintln!("{}\nRun: {COMMAND} --record", stale.join("\n"));
            return Ok(false);
        }
        println!(
            "progress up to date: {done}/{total} MVP done, {doing} in progress; post-MVP {post_done}/{post_total}"
        );
        return Ok(true);
    }

    let mut outputs = vec![(progress_path, rendered)];
    if record {
        outputs.push((history_path, format_history(&history)));
    }
    if readme_rendered != readme_text {
        outputs.push((readme_path, readme_rendered));
    }
    if guide_rendered != guide_text {
        outputs.push((guide_path, guide_rendered));
    }
    write_all(&outputs)?;
    println!(
        "PROGRESS.md: {done}/{total} MVP done ({}), {doing} in progress; post-MVP {post_done}/{post_total}",
        pct(done, total)
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROADMAP: &str = "\
# M0 — Bootstrap
Deps: none.

## 0.1 Group
- [x] 0.1.1 Done leaf
- [~] 0.1.2 Doing leaf
- 0.1.3 Parent
  - [ ] 0.1.3.1 Child

# M1 — Format (`persia-format`)
Deps: M0. (Parallel with M2.)
- [ ] 1.1 Todo leaf

# M2 — Later
Deps: M0–M1
- [ ] 2.1 Leaf
";

    #[test]
    fn parses_milestones_leaves_and_deps() {
        let ms = parse_roadmap(ROADMAP).unwrap();
        let keys: Vec<_> = ms.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["M0", "M1", "M2"]);
        assert_eq!(
            ms[0]
                .leaves
                .iter()
                .map(|l| l.id.as_str())
                .collect::<Vec<_>>(),
            ["0.1.1", "0.1.2", "0.1.3.1"]
        );
        assert_eq!(ms[0].leaves[1].status, Status::Doing);
        assert_eq!(ms[1].deps, ["M0"]);
        assert_eq!(ms[1].short_title(), "Format");
        assert_eq!(ms[2].deps, ["M0", "M1"]);
    }

    #[test]
    fn deps_parsing() {
        assert_eq!(parse_deps("none."), Vec::<String>::new());
        assert_eq!(parse_deps("M1, M3, M4."), ["M1", "M3", "M4"]);
        assert_eq!(parse_deps("M5 (M6 for end-to-end)."), ["M5"]);
        assert_eq!(parse_deps("M1–M3 (can start early)."), ["M1", "M2", "M3"]);
        assert_eq!(
            parse_deps("M11 (stable proto); M13 for shard-awareness."),
            ["M11", "M13"]
        );
        assert_eq!(parse_deps("M2 - M4"), ["M2", "M3", "M4"]);
        // Written text is kept: malformed keys become unknown dependencies, never silently normalized or dropped.
        assert_eq!(parse_deps("M01"), ["M01"]);
        assert_eq!(parse_deps("M99999999999"), ["M99999999999"]);
        assert_eq!(parse_deps("M1–M99999999999"), ["M1", "M99999999999"]);
        assert_eq!(parse_deps("Max, M"), Vec::<String>::new());
    }

    #[test]
    fn reports_every_structural_error() {
        let bad = "# M0 — A\n- 0.1 no box\n- [x] 0.2 parent\n  - [?] 0.2.1 bad\n- [ ] 0.2.1 dup\n- [ ] 1.1 wrong milestone\n# M1 — B\nDeps: M9\n";
        let err = parse_roadmap(bad).unwrap_err().to_string();
        for expected in [
            "duplicate ids: 0.2.1",
            "line 2: leaf 0.1 has no status checkbox",
            "line 3: 0.2 has children, so its status is derived; remove [x]",
            "line 4: leaf 0.2.1 has unknown status [?]",
            "line 6: item 1.1 is outside its milestone",
            "M1: unknown dependency M9",
        ] {
            assert!(err.contains(expected), "missing {expected:?} in:\n{err}");
        }
    }

    #[test]
    fn dependency_cycles_are_errors() {
        let cyclic = "# M0 — A\nDeps: M1\n# M1 — B\nDeps: M0\n# M2 — C\nDeps: M2\n";
        let err = parse_roadmap(cyclic).unwrap_err().to_string();
        assert!(err.contains("dependency cycle: M0 -> M1 -> M0"), "{err}");
        assert!(parse_roadmap("# M0 — A\nDeps: none\n# M1 — B\nDeps: M0\n").is_ok());
    }

    #[test]
    fn bad_history_is_an_error_with_context_not_a_panic() {
        let huge = "date,done,in_progress,total\n2026-01-01,200000000000000000,0,1\n";
        assert!(
            parse_history(huge)
                .unwrap_err()
                .to_string()
                .contains("implausible count")
        );
        let junk = "date,done,in_progress,total\n2026-01-01,x,0,1\n";
        assert!(format!("{:#}", parse_history(junk).unwrap_err()).contains("progress-history.csv"));
        assert_eq!(pct(usize::MAX, 1), format!("{}%", usize::MAX));
    }

    #[test]
    fn item_syntax() {
        assert_eq!(
            parse_item("- [x] 1.2.3 text"),
            Some((Some('x'), "1.2.3", "text"))
        );
        assert_eq!(parse_item("  - 1.2 Parent"), Some((None, "1.2", "Parent")));
        assert_eq!(parse_item("- 1 not an id"), None);
        assert_eq!(parse_item("- 1.2. trailing dot"), None);
        assert_eq!(parse_item("- [ab] 1.2 x"), None);
        assert_eq!(parse_item("## 1.2 heading"), None);
    }

    #[test]
    fn rounding_matches_python_half_even() {
        // Python: round(2.5) == 2, round(3.5) == 4, f"{12.5:.0f}" == "12"
        assert_eq!(div_round_half_even(5, 2), 2);
        assert_eq!(div_round_half_even(7, 2), 4);
        assert_eq!(pct(1, 8), "12%");
        assert_eq!(pct(3, 8), "38%");
        assert_eq!(pct(0, 0), "—");
        assert_eq!(bar(1, 1, 4, 10), "██▒▒░░░░░░");
        assert_eq!(bar(0, 0, 0, 3), "░░░");
    }

    #[test]
    fn states_and_reduced_edges() {
        let ms = parse_roadmap(ROADMAP).unwrap();
        let by_key: BTreeMap<&str, &Milestone> = ms.iter().map(|m| (m.key.as_str(), m)).collect();
        assert_eq!(milestone_state(&ms[0], &by_key, 0), State::Doing);
        assert_eq!(milestone_state(&ms[1], &by_key, 0), State::Blocked);
        // M2 -> {M0, M1}: M0 -> M2 is implied through M1.
        assert_eq!(
            reduced_edges(&ms),
            [("M0".into(), "M1".into()), ("M1".into(), "M2".into())]
        );
    }

    #[test]
    fn history_round_trip() {
        let text = "date,done,in_progress,total\n2026-10-07,1,2,389\n2026-10-08,3,0,390\n";
        let rows = parse_history(text).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(format_history(&rows), text);
        assert!(parse_history("nope\n").is_err());
        assert!(parse_history("date,done,in_progress,total\n2026-10-07,x,0,1\n").is_err());
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_735), (2026, 10, 9));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert!(is_iso_date("2026-10-09"));
        assert!(!is_iso_date("2026-1-09"));
    }

    #[test]
    fn real_roadmap_parses_and_renders() {
        let ms = parse_roadmap(include_str!("../../ROADMAP.md")).unwrap();
        assert!(ms.len() >= 16);
        let mvp_leaves: usize = ms
            .iter()
            .filter(|m| is_mvp(m))
            .map(|m| m.leaves.len())
            .sum();
        let post_leaves: usize = ms
            .iter()
            .filter(|m| !is_mvp(m))
            .map(|m| m.leaves.len())
            .sum();
        let (done, _, total) = totals(ms.iter().filter(|m| is_mvp(m)));
        assert_eq!(total, mvp_leaves);
        let out = render(&ms, &[]);
        assert!(out.starts_with("<!-- GENERATED by `cargo xtask progress`"));
        assert!(out.contains("_No snapshots yet."));
        assert!(out.contains(&format!("**{done}/{total} leaves done")));
        if post_leaves > 0 {
            assert!(out.contains("## Post-MVP"), "{out}");
            assert!(
                !out.contains(&format!("{done}/{}", total + post_leaves)),
                "{out}"
            );
        }
    }

    #[test]
    fn version_labels() {
        for later in [
            "v1.1",
            "v1.2",
            "v2",
            "v2.0",
            "v10.0",
            "v1.1.3",
            "post-v1",
            "post-v2.0",
        ] {
            assert!(is_later_version(later), "{later}");
        }
        for not in [
            "v1.0",
            "v1",
            "v0.9",
            "v1.0.5",
            "v",
            "v1.",
            "v.1",
            "v1.x",
            "1.1",
            "V1.1",
            "found in 6.1",
            "post-v",
            "post-vx",
            "post-v1.",
        ] {
            assert!(!is_later_version(not), "{not}");
        }
        for later in [
            "(v1.1) A leaf",
            "(post-v1) A leaf",
            "A leaf (found in 6.1) (v1.1)",
            "A leaf (v1.1).",
            "A leaf (v1.1) Done as: deferred work, see 6.1.8.",
            "A leaf (v1.1). Done as: x.",
            "A leaf (v1.1); Done as: x.",
        ] {
            assert_eq!(later_label(later), Ok(true), "{later}");
        }
        for mvp in [
            "(v1.0) A leaf",
            "A leaf (v1.0)",
            "(v1.0) [T] A leaf (found in 6.1)",
            "An MVP leaf. Done as: the rest moved to 6.5.6 (v1.1).",
            "A leaf named after v1.1 (found in 6.1)",
            "A leaf (post-v) with a malformed label",
        ] {
            assert_eq!(later_label(mvp), Ok(false), "{mvp}");
        }
        // A later label the rule does not place would silently count the leaf as MVP: an error instead.
        for misplaced in [
            "A (v1.1) label in the middle of the text",
            "A leaf (v1.1) and more text",
            "A leaf (v1.1) (found in 6.1)",
            "A leaf (v1.1, found in 6.1)",
            "A leaf (ADR-0029; v1.1)",
            "A leaf (found in 6.1) (post-v1; see 8.2.11) more",
            "[T] (v1.1) A label after the test mark",
            "A leaf (post-v1) Done later. Done as: x.",
        ] {
            let err = later_label(misplaced).unwrap_err();
            assert!(
                err.contains("must stand alone in its parentheses"),
                "{misplaced}: {err}"
            );
        }
        let err =
            parse_roadmap("# M0 — Bootstrap\nDeps: none.\n- [ ] 0.1 A (v1.1) misplaced label\n")
                .unwrap_err();
        assert!(
            format!("{err:#}").contains("line 3: leaf 0.1: version label (v1.1)"),
            "{err:#}"
        );
        // Outside the MVP a label changes nothing, so it is not checked.
        assert!(
            parse_roadmap("# M16 — Later (target: v1.1)\nDeps: none.\n- [ ] 16.1 A (v2.0) label\n")
                .is_ok()
        );
    }

    #[test]
    fn a_milestone_of_later_leaves_only_waits_for_its_dependencies() {
        let text = "\
# M0 — Bootstrap
Deps: none.
- [ ] 0.1 Open leaf

# M1 — Labels only
Deps: M0.
- [ ] 1.1 (v1.1) Every leaf is later

# M2 — Needs M1
Deps: M1.
- [ ] 2.1 Todo leaf
";
        let ms = parse_roadmap(text).unwrap();
        let by_key: BTreeMap<&str, &Milestone> = ms.iter().map(|m| (m.key.as_str(), m)).collect();
        let state = |key: &str| milestone_state(by_key[key], &by_key, 0);
        assert_eq!(state("M0"), State::Ready);
        assert_eq!(state("M1"), State::Blocked);
        assert_eq!(state("M2"), State::Blocked);
        let ready = render(&ms, &[]);
        let ready = ready.split("## Ready next").nth(1).unwrap();
        assert!(
            ready.contains("`0.1`") && !ready.contains("`2.1`"),
            "{ready}"
        );
    }

    #[test]
    fn later_labelled_leaves_do_not_hold_their_milestone_open() {
        let text = "\
# M0 — Bootstrap
Deps: none.
- [x] 0.1 Done leaf
- [ ] 0.2 (v1.1) Deferred by its leading label
- [~] 0.3 Deferred by its trailing label (post-v1)
- [x] 0.4 Done later (v2.0) Done as: shipped early.

# M1 — Format
Deps: M0.
- [ ] 1.1 Todo leaf
- [ ] 1.2 (v1.0) An MVP label keeps the leaf in the MVP

# M2 — Labels only
Deps: none.
- [ ] 2.1 (v1.1) Every leaf is later

# M3 — Needs M2
Deps: M2.
- [ ] 3.1 Todo leaf

# M16 — Later (target: v1.1)
Deps: M1.
- [ ] 16.1 Not yet
";
        let ms = parse_roadmap(text).unwrap();
        let ids = |leaves: &[Leaf]| leaves.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&ms[0].leaves), ["0.1"]);
        assert_eq!(ids(&ms[0].later), ["0.2", "0.3", "0.4"]);
        assert_eq!(ids(&ms[1].leaves), ["1.1", "1.2"]);
        assert!(
            ms[4].later.is_empty(),
            "a post-MVP milestone files nothing as later"
        );
        assert_eq!(totals(ms.iter().filter(|m| is_mvp(m))), (1, 0, 4));
        assert_eq!(post_mvp_totals(&ms), (1, 1, 5));

        let by_key: BTreeMap<&str, &Milestone> = ms.iter().map(|m| (m.key.as_str(), m)).collect();
        let state = |key: &str| milestone_state(by_key[key], &by_key, 0);
        assert_eq!(state("M0"), State::Done);
        assert_eq!(state("M1"), State::Ready);
        assert_eq!(
            state("M2"),
            State::Done,
            "a milestone of later leaves only blocks nothing"
        );
        assert_eq!(state("M3"), State::Ready);

        let out = render(&ms, &[]);
        assert!(out.contains("**1/4 leaves done (25%)**"), "{out}");
        assert!(
            out.contains("Post-MVP: **1/5 leaves done (20%)** · 1 in progress"),
            "{out}"
        );
        let later = out
            .split("### Later-version leaves in MVP milestones")
            .nth(1)
            .unwrap();
        let later = later.split("### In progress (post-MVP)").next().unwrap();
        assert!(
            later.contains("- [ ] `0.2` (v1.1) Deferred by its leading label (M0)"),
            "{later}"
        );
        assert!(later.contains("- [~] `0.3`"), "{later}");
        assert!(later.contains("- [x] `0.4`"), "{later}");
        assert!(later.contains("`2.1`"), "{later}");
        let post_doing = out.split("### In progress (post-MVP)").nth(1).unwrap();
        let post_doing = post_doing.split("### Ready (post-MVP)").next().unwrap();
        assert!(post_doing.contains("`0.3`"), "{post_doing}");
        let mvp_doing = out.split("## In progress (MVP)").nth(1).unwrap();
        let mvp_doing = mvp_doing.split("## Ready next").next().unwrap();
        assert!(!mvp_doing.contains("`0.3`"), "{mvp_doing}");
        let ready = out.split("## Ready next").nth(1).unwrap();
        let ready = ready.split("## Burn-up").next().unwrap();
        assert!(
            ready.contains("`1.1`") && ready.contains("`3.1`"),
            "{ready}"
        );
        assert!(
            !ready.contains("`0.2`") && !ready.contains("`2.1`"),
            "{ready}"
        );
        let table = out.split("## Milestones").nth(1).unwrap();
        assert!(table.contains("| **M0** Bootstrap | ✅ done |"), "{table}");
    }

    #[test]
    fn post_mvp_leaves_do_not_move_the_mvp_percentage() {
        let text = "\
# M0 — Bootstrap
Deps: none.
- [x] 0.1 Done leaf

# M15 — Release
Deps: M0.
- [ ] 15.1 Ship

# M16 — Later (target: v1.1)
Deps: M15.
- [ ] 16.1 Not yet
- [ ] 16.2 Also not
";
        let ms = parse_roadmap(text).unwrap();
        assert_eq!(ms[2].short_title(), "Later (v1.1)");
        assert_eq!(totals(ms.iter().filter(|m| is_mvp(m))), (1, 0, 2));
        assert_eq!(totals(ms.iter().filter(|m| !is_mvp(m))), (0, 0, 2));
        let out = render(&ms, &[]);
        assert!(out.contains("**1/2 leaves done (50%)**"), "{out}");
        assert!(out.contains("Post-MVP: **0/2 leaves done (0%)**"), "{out}");
        assert!(out.contains("## Post-MVP"), "{out}");
        assert!(!out.contains("1/4"), "{out}");
        let ready = out.split("## Ready next").nth(1).unwrap();
        let ready = ready.split("## Burn-up").next().unwrap();
        assert!(ready.contains("15.1"), "{ready}");
        assert!(!ready.contains("16.1"), "{ready}");
        let graph = out.split("```mermaid").nth(1).unwrap();
        let graph = graph.split("```").next().unwrap();
        assert!(graph.contains("M15"), "{graph}");
        assert!(!graph.contains("M16"), "{graph}");
    }

    #[test]
    fn short_title_escapes_quotes_in_the_version_target() {
        let text = "\
# M1 — Later (target: v1.1 \"x\")
Deps: none.
- [ ] 1.1 Leaf
";
        let ms = parse_roadmap(text).unwrap();
        assert_eq!(ms[0].short_title(), "Later (v1.1 'x')");
        let out = render(&ms, &[]);
        let graph = out.split("```mermaid").nth(1).unwrap();
        let graph = graph.split("```").next().unwrap();
        assert!(graph.contains("Later (v1.1 'x')"), "{graph}");
        assert!(!graph.contains("\"x\""), "{graph}");
    }

    #[test]
    fn post_mvp_doing_leaves_stay_out_of_the_mvp_in_progress_list() {
        let text = "\
# M0 — Bootstrap
Deps: none.
- [~] 0.1 Mvp doing

# M16 — Later (target: v1.1)
Deps: M0.
- [~] 16.1 Post doing
";
        let ms = parse_roadmap(text).unwrap();
        let out = render(&ms, &[]);
        let mvp = out.split("## In progress (MVP)").nth(1).unwrap();
        let mvp = mvp.split("## Ready next").next().unwrap();
        assert!(mvp.contains("`0.1`"), "{mvp}");
        assert!(!mvp.contains("`16.1`"), "{mvp}");
        let post = out.split("### In progress (post-MVP)").nth(1).unwrap();
        let post = post.split("### Ready (post-MVP)").next().unwrap();
        assert!(post.contains("`16.1`"), "{post}");
        assert!(!post.contains("`0.1`"), "{post}");
    }

    /// A failed write leaves every output as it was: none is replaced, and no staged file stays behind.
    #[test]
    fn a_failed_write_replaces_no_output() {
        let dir = std::env::temp_dir().join(format!("xtask-write-all-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join("PROGRESS.md");
        std::fs::write(&first, "old").unwrap();
        // A file inside a directory that does not exist cannot be staged.
        let missing = dir.join("no-such-dir").join("README.md");
        let err = write_all(&[(first.clone(), "new".into()), (missing, "new".into())]);
        assert!(err.is_err());
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "old");
        assert!(!staging(&first).exists());
        write_all(&[(first.clone(), "new".into())]).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A progress run holds an exclusive lock: another run's lock on the same checkout waits until it is released;
    /// and each process stages under its own name.
    #[test]
    fn runs_are_serialized_and_stage_under_their_own_names() {
        let dir = std::env::temp_dir().join(format!("xtask-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let held = lock(&dir).unwrap();
        let other = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join("target").join("xtask-progress.lock"))
            .unwrap();
        assert!(matches!(
            other.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(held);
        // A process another test spawns in parallel shares the locked file for a moment (between its fork and its exec,
        // which closes the descriptor), so a `try_lock` right after the drop may still see it held. Retry, yielding,
        // for a bounded time: a lock that is never released fails here instead of hanging the test.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match other.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::yield_now();
                }
                Err(e) => panic!("the lock was not released after the drop: {e:?}"),
            }
        }
        let staged = staging(&dir.join("PROGRESS.md"));
        assert!(
            staged
                .to_string_lossy()
                .ends_with(&format!(".xtask-tmp.{}", std::process::id())),
            "{}",
            staged.display()
        );
        drop(other);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
