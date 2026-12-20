//! Samples keep to the two limits a search reads on the database's clock (ROADMAP 10.5.43).
//!
//! A search reads two limits on the database's monotonic clock, which is the system's unless a test injects one: a
//! request's timeout (`SearchRequest::timeout`, `"timeout_ms"`), a hard limit past which the search fails with
//! `ErrorCode::Cancelled`, and the relaxation budget (`budget_ms`, 50 ms by default), past which the cascade stops
//! and only L5 `fallback` still fills a page that would be empty. The samples run as tests on that clock, so on a
//! machine that stalls, a sample with a short timeout fails, and one that states what a step from L1 to L4, or L6,
//! returns fails or prints something else. ROADMAP 10.5.41 and 10.5.42 found the samples that did, by hand, with a
//! probe that is not in the repository (the fallback clocks advancing 51 ms on every read). This check reads the
//! samples' text instead: a new sample that sets a timeout other than zero under 5 seconds, or that names a
//! relaxation outcome without the largest budget or an entry, fails it (what it does not read is listed below).
//!
//! **Samples read** ([`tree_samples`]):
//!
//! - every block rustdoc reads as Rust on a page `crates/persia-docs/src/guides.rs` lists (the website guides);
//! - every `crates/persia/examples/*.rs`, the whole file;
//! - every block rustdoc reads as Rust in a doc comment under `crates/persia/src` (`persia`'s doctests), with its
//!   hidden lines ([`doc_samples`]).
//!
//! **The timeout rule** ([`timeouts`]). A timeout a sample sets is zero or at least [`TIMEOUT_FLOOR_MS`], 5 seconds
//! (the value 10.5.42 chose; exactly 5 seconds passes). It is read from `.timeout(<argument>)` when the argument is
//! `Duration::ZERO`, `Duration::from_secs(N)` or `Duration::from_millis(N)`, and from the JSON key
//! `"timeout_ms": N`, with `N` a plain integer and the whole on one line. Any other argument or value (a variable,
//! another constructor, arithmetic, a placeholder, an argument on the next line) is refused: the check cannot read
//! it. There is no list for timeouts; a sample that needs another form, such as one showing that a bad `timeout_ms`
//! is refused, extends this check.
//!
//! **The relaxation rule** ([`names_outcome`], [`sets_budget`]). A sample with a line that names a relaxation
//! outcome (the text `relaxation.`, `.relaxation` or `RelaxLevel::`) sets the largest budget somewhere,
//! [`BUDGET_MS`]: `"budget_ms": 60000` in a JSON string, or `budget_ms(60_000)`, outside a comment.
//! Without it, each such line of the sample is in [`EXCUSED`], by its file and its text, with its [`Reason`]. An
//! entry excuses one line: a line added to a sample needs its own entry, also when its text is already listed for
//! another line of the file, and an entry no line needs fails the check.
//!
//! **Not covered.** The probe stays the manual check for these:
//!
//! - `persia-engine`'s doctests: two of the four doctests 10.5.41 changed are there (`relax::Correction`,
//!   `RelaxedExplanation`), and `QueryRequest::with_timeout`'s sets 100 ms on a request it never runs;
//! - a sample no line of which names an outcome as above: one that asserts only hits which a step past L0 gives,
//!   or that reads the outcome another way (`hit.level`, `Hit::step`, a local variable, the response JSON);
//! - where the budget is set: one `budget_ms` 60000 passes the whole sample, also when it is on another collection
//!   or another request than the one a line asserts, in a string literal that is no request (the text
//!   `budget_ms(60_000)` in a printed message), or in a comment that a line read on its own does not show to be one
//!   (a line is read as if it began in code): on a line that closes a string literal begun on a line before, or on
//!   a line of a block comment (`/* */`) begun on a line before;
//! - whether an entry's reason is true: review reads it;
//! - blocks that are not Rust (a response JSON a page shows), the SPEC's examples, and the README's and the landing
//!   page's quickstart, which `samples.rs` holds equal to the getting-started guide's first sample, read here;
//! - forms this reader does not see: an example in a directory of its own (`examples/<name>/main.rs`), the doctests
//!   of the other crates, a doc attribute that is not one plain string on a line (`doc = concat!(...)`), a timeout
//!   set without the text `.timeout(` (`SearchRequest::timeout(request, limit)`), and a JSON key whose colon is on
//!   another line.

use std::path::Path;

use super::guides::{doctest, fences, read, root};
use super::samples::doctested_pages;
use crate::miri_filters::without_comments;

/// The smallest timeout a sample may set, other than zero (ROADMAP 10.5.42 chose 5 seconds for the faceted-search
/// guide's `## Deadlines` sample, the value the `SearchRequest::timeout` doctest had).
const TIMEOUT_FLOOR_MS: u64 = 5_000;

/// The relaxation budget a sample sets: the largest `budget_ms` allows (ROADMAP 10.5.41).
const BUDGET_MS: u64 = 60_000;

/// Why a line that names a relaxation outcome needs no budget: what it states does not depend on the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    /// It states what L0, the exact level, returns. The budget starts when L0 ends, so L0 is never cut by it.
    ExactLevel,
    /// It states that L5 `fallback` answered a query no earlier step matches. Past the budget, L5 still runs for a
    /// page that would be empty (ROADMAP 8.1.33), so it answers whether or not the budget has passed.
    Fallback,
    /// It prints the outcome and asserts nothing about it. The sample says when the printed line holds.
    Prints,
}

/// One line that names a relaxation outcome in a sample without the budget.
struct Excused {
    /// The sample's file, relative to the repository root.
    file: &'static str,
    /// The line, trimmed (a doc comment's line without its `///`).
    line: &'static str,
    reason: Reason,
}

const PERSIA_SEARCH: &str = "crates/persia/src/search.rs";

/// Every line that names a relaxation outcome in a sample that does not set the budget. Keep it minimal: a sample
/// that states what a step from L1 to L4, or L6, returns sets `budget_ms` 60000 instead.
const EXCUSED: &[Excused] = &[
    // The `## Explain` sample: `hello` matches a document as typed.
    Excused {
        file: "website/src/content/docs/guide/faceted-search.md",
        line: "assert_eq!((relaxed.level, relaxed.step), (RelaxLevel::Exact, 0));",
        reason: Reason::ExactLevel,
    },
    // The quickstart (ROADMAP 10.5.44): its comment says when the printed line holds.
    Excused {
        file: "website/src/content/docs/guide/getting-started.md",
        line: r#"println!("{:?} {:?}", page.relaxation.level, page.relaxation.corrected());"#,
        reason: Reason::Prints,
    },
    // The `## Settings` sample: no document holds `purple`, and no word is within its edit distance.
    Excused {
        file: "website/src/content/docs/guide/typo-tolerant-search.md",
        line: "assert_eq!(page.relaxation.fallback(), Some(FallbackOrder::Recency)); // the schema has no static rank",
        reason: Reason::Fallback,
    },
    // `SearchResponse`.
    Excused {
        file: PERSIA_SEARCH,
        line: "assert_eq!(page.relaxation.level, RelaxLevel::Exact); // L0 had a hit",
        reason: Reason::ExactLevel,
    },
    // `Hit`.
    Excused {
        file: PERSIA_SEARCH,
        line: r#"assert_eq!((hit.document.id(), hit.level), ("n1", RelaxLevel::Exact));"#,
        reason: Reason::ExactLevel,
    },
    // `Relaxation::fallback`: `purple` matches nothing, then `hello` matches as typed.
    Excused {
        file: PERSIA_SEARCH,
        line: "assert_eq!(response.relaxation.fallback(), Some(FallbackOrder::Recency)); // no static rank",
        reason: Reason::Fallback,
    },
    Excused {
        file: PERSIA_SEARCH,
        line: r##"assert_eq!(notes.search_json(r#"{"q": "hello"}"#)?.relaxation.fallback(), None);"##,
        reason: Reason::ExactLevel,
    },
    // `Relaxation::filters_dropped`.
    Excused {
        file: PERSIA_SEARCH,
        line: r##"assert!(!notes.search_json(r#"{"q": "hello"}"#)?.relaxation.filters_dropped());"##,
        reason: Reason::ExactLevel,
    },
];

/// A sample: its file, relative to the repository root, and its lines with their numbers in that file.
#[derive(Debug, PartialEq, Eq)]
struct Sample {
    file: String,
    lines: Vec<(usize, String)>,
}

/// What [`check`] found, and how much it read (a rule that reads nothing checks nothing).
#[derive(Debug, Default)]
struct Report {
    /// The lines that break a rule and the entries nothing needs, as messages.
    found: Vec<String>,
    /// The timeouts read from typed calls, allowed or not.
    typed_timeouts: usize,
    /// The timeouts read from request JSON, allowed or not.
    json_timeouts: usize,
    /// The samples that name a relaxation outcome and set the budget.
    budgeted: usize,
}

/// The integer `text` starts with (digits, and `_` between them as Rust allows), and what follows it.
fn number(text: &str) -> Option<(u64, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '_')
        .unwrap_or(text.len());
    let (digits, rest) = text.split_at(end);
    if !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let value = digits.replace('_', "").parse().ok()?;
    Some((value, rest))
}

/// What the JSON key `key` is set to on `line`, once per `"key":` (the quotes may be escaped, as in a plain string
/// literal): the integer, or the text in its place when it is no plain integer. `key` elsewhere (prose, an index
/// `["key"]`) sets nothing.
fn json_values<'a>(line: &'a str, key: &str) -> Vec<Result<u64, &'a str>> {
    let mut values = Vec::new();
    for (at, _) in line.match_indices(key) {
        let quoted = line.get(..at).is_some_and(|before| before.ends_with('"'));
        let after = line.get(at + key.len()..).unwrap_or_default();
        let Some(value) = after
            .strip_prefix('\\')
            .unwrap_or(after)
            .strip_prefix('"')
            .and_then(|rest| rest.trim_start().strip_prefix(':'))
            .map(str::trim_start)
            .filter(|_| quoted)
        else {
            continue;
        };
        values.push(match number(value) {
            // `5000.5`, `5000ms` and `5e3` are no plain integer.
            Some((n, rest)) if !rest.starts_with(|c: char| c.is_alphanumeric() || c == '.') => {
                Ok(n)
            }
            _ => Err(value),
        });
    }
    values
}

/// The argument of each `name(` call on `line`: the text up to the parenthesis that closes it, or `None` when the
/// line ends first.
fn call_arguments<'a>(line: &'a str, name: &str) -> Vec<Option<&'a str>> {
    let open = format!("{name}(");
    line.match_indices(&open)
        .map(|(at, _)| {
            let argument = line.get(at + open.len()..).unwrap_or_default();
            let mut depth = 0usize;
            for (end, c) in argument.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' if depth == 0 => return argument.get(..end),
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            None
        })
        .collect()
}

/// The milliseconds of a timeout argument the check reads: `Duration::ZERO`, `Duration::from_secs(N)` and
/// `Duration::from_millis(N)`, also with the `std::time::` path. `None` for anything else.
fn duration_ms(argument: &str) -> Option<u64> {
    let argument = argument.trim();
    let argument = argument.strip_prefix("std::time::").unwrap_or(argument);
    if argument == "Duration::ZERO" {
        return Some(0);
    }
    [
        ("Duration::from_secs(", 1000),
        ("Duration::from_millis(", 1),
    ]
    .into_iter()
    .find_map(|(constructor, ms)| {
        let inner = argument.strip_prefix(constructor)?.strip_suffix(')')?;
        let (n, rest) = number(inner.trim())?;
        rest.is_empty().then(|| n.saturating_mul(ms))
    })
}

/// The timeouts the typed call sets on `line`, in milliseconds: each `.timeout(<argument>)`. `Err` holds the text
/// of one the check cannot read. `.timeout()` without an argument sets nothing.
fn typed_timeouts(line: &str) -> Vec<Result<u64, String>> {
    call_arguments(line, ".timeout")
        .into_iter()
        .filter(|argument| argument.is_none_or(|a| !a.trim().is_empty()))
        .map(|argument| {
            let text = argument.unwrap_or("an argument that does not end on the line");
            argument.and_then(duration_ms).ok_or(text.trim().to_owned())
        })
        .collect()
}

/// The timeouts a request JSON sets on `line`, in milliseconds: each `"timeout_ms": N`. `Err` holds the text of a
/// value that is no plain integer.
fn json_timeouts(line: &str) -> Vec<Result<u64, String>> {
    json_values(line, "timeout_ms")
        .into_iter()
        .map(|value| value.map_err(str::to_owned))
        .collect()
}

/// The timeouts `line` sets, in both forms: [`typed_timeouts`], then [`json_timeouts`].
fn timeouts(line: &str) -> Vec<Result<u64, String>> {
    let mut timeouts = typed_timeouts(line);
    timeouts.extend(json_timeouts(line));
    timeouts
}

/// Whether a sample may set a timeout of `ms`: zero (the sample shows the search failing) or the floor and above.
fn allowed(ms: u64) -> bool {
    ms == 0 || ms >= TIMEOUT_FLOOR_MS
}

/// Whether `line` names a relaxation outcome, by its text: `relaxation.`, `.relaxation` (the response's field, read
/// or reached through a chain that continues on the next line) or `RelaxLevel::`. A comment that holds one counts.
/// The text also matches a schema builder's `.relaxation(...)` and a schema's `.relaxation()`: a sample with such a
/// line and no budget is refused, and the first one adds a [`Reason`] for a line that states no outcome.
fn names_outcome(line: &str) -> bool {
    ["relaxation.", ".relaxation", "RelaxLevel::"]
        .iter()
        .any(|name| line.contains(name))
}

/// Whether `line` sets the relaxation budget to [`BUDGET_MS`]: `"budget_ms": 60000` or `budget_ms(60_000)`. A
/// comment that begins on the line sets nothing: the line is read without its comments ([`without_comments`], which
/// keeps a `//` inside a string literal that begins on the line), so neither a comment line, also a hidden one, nor
/// a comment that follows code on the line (ROADMAP 10.5.45). A doctest's hidden line of code does set it. Each
/// line is read on its own, as if it began in code: on a line that closes a string literal begun on a line before,
/// a comment is not told apart from the string, and a line of a block comment begun on a line before is read as
/// code.
fn sets_budget(line: &str) -> bool {
    let line = without_comments(line);
    let line = line.as_str();
    let call = |argument: Option<&str>| {
        argument
            .and_then(|a| number(a.trim()))
            .is_some_and(|(n, rest)| n == BUDGET_MS && rest.is_empty())
    };
    json_values(line, "budget_ms").contains(&Ok(BUDGET_MS))
        || call_arguments(line, "budget_ms").into_iter().any(call)
}

/// The two rules over `samples`, with `excused` as the list: every line that breaks one, and every entry of the
/// list that no line needs. An entry excuses one line, so two lines with one text need two entries.
fn check(samples: &[Sample], excused: &[Excused]) -> Report {
    let mut report = Report::default();
    let mut used = vec![false; excused.len()];
    for sample in samples {
        let file = &sample.file;
        for (n, line) in &sample.lines {
            let (typed, json) = (typed_timeouts(line), json_timeouts(line));
            report.typed_timeouts += typed.len();
            report.json_timeouts += json.len();
            for timeout in typed.into_iter().chain(json) {
                match timeout {
                    Ok(ms) if allowed(ms) => {}
                    Ok(ms) => report.found.push(format!(
                        "{file}:{n}: a timeout of {ms} ms: a sample's timeout is 0 or at least {TIMEOUT_FLOOR_MS} ms, \
                         the floor ROADMAP 10.5.42 chose"
                    )),
                    Err(text) => report.found.push(format!(
                        "{file}:{n}: the timeout `{text}` is not one this check reads: write `Duration::ZERO`, \
                         `Duration::from_secs(N)`, `Duration::from_millis(N)` or `\"timeout_ms\": N` on one line"
                    )),
                }
            }
        }
        let naming = || sample.lines.iter().filter(|(_, line)| names_outcome(line));
        if naming().next().is_none() {
            continue;
        }
        if sample.lines.iter().any(|(_, line)| sets_budget(line)) {
            report.budgeted += 1;
            continue;
        }
        for (n, line) in naming() {
            // The first entry for this line that no earlier line took.
            let entry = excused
                .iter()
                .zip(&used)
                .position(|(e, used)| !used && e.file == file && e.line == line.trim());
            match entry {
                Some(at) => used[at] = true,
                None => report.found.push(format!(
                    "{file}:{n}: `{}` names a relaxation outcome in a sample that does not set `budget_ms` to \
                     {BUDGET_MS}: on a machine that stalls past the default budget after L0, the cascade skips the \
                     steps left from L1 to L4 and L6, and L5 `fallback` fills a page that would be empty (ROADMAP \
                     10.5.41). Set the budget and say why, or list the line in EXCUSED with its reason (an entry \
                     excuses one line)",
                    line.trim()
                )),
            }
        }
    }
    for (entry, used) in excused.iter().zip(used) {
        if !used {
            report.found.push(format!(
                "EXCUSED lists `{}` of {} ({:?}), which no line of a sample without the budget needs: remove the \
                 entry",
                entry.line, entry.file, entry.reason
            ));
        }
    }
    report
}

/// The doc text of a source line when it is one: what follows `///` (not `////`) or `//!`, or the string of a
/// `doc = "..."` attribute (`persia`'s `internal` modules open their fences with `#[cfg_attr(..., doc = " ```")]`).
fn doc_line(line: &str) -> Option<&str> {
    let line = line.trim_start();
    if let Some(text) = line.strip_prefix("///") {
        return (!text.starts_with('/')).then_some(text);
    }
    if let Some(text) = line.strip_prefix("//!") {
        return Some(text);
    }
    let attribute = line
        .strip_prefix("#[")
        .or_else(|| line.strip_prefix("#!["))?;
    let (_, text) = attribute.split_once("doc = \"")?;
    text.strip_suffix("\")]")
        .or_else(|| text.strip_suffix("\"]"))
}

/// The doctests of a source file: the blocks rustdoc reads as Rust in each run of consecutive doc lines
/// ([`doc_line`]), hidden lines included, or why the file cannot be read that way: a doc form this reader does not
/// take, or a block that does not close within its run (rustdoc would run the rest of the comment as code, and
/// this reader would drop it).
///
/// Where two `cfg_attr` lines open one block (`" ```"` with a feature, `" ```ignore"` without), the first opens it
/// and the second is a line of it: the block is read as the feature builds it.
fn doc_samples(file: &str, text: &str) -> Result<Vec<Sample>, String> {
    let mut samples = Vec::new();
    let mut run: Vec<(usize, &str)> = Vec::new();
    // One line past the end closes the last run.
    for (at, line) in text.lines().chain([""]).enumerate() {
        let n = at + 1;
        if ["doc = include_str!", "/**", "/*!"]
            .iter()
            .any(|form| line.contains(form))
        {
            return Err(format!(
                "{file}:{n}: a doc comment form this check does not read"
            ));
        }
        if let Some(doc) = doc_line(line) {
            run.push((n, doc));
            continue;
        }
        if run.is_empty() {
            continue;
        }
        let docs: Vec<&str> = run.iter().map(|(_, doc)| *doc).collect();
        let docs = docs.join("\n");
        // Two more fence lines make one empty block after the run's last line exactly when every block before
        // them is closed.
        let closed = format!("{docs}\n```\n```");
        if fences(&closed).last().map(|block| block.at) != Some(run.len() + 1) {
            return Err(format!(
                "{file}:{}: a code block of this doc comment does not close before the comment ends",
                run.first().map_or(n, |(first, _)| *first)
            ));
        }
        for block in fences(&docs) {
            if !doctest(block.info).rust {
                continue;
            }
            let lines = block
                .lines
                .iter()
                .filter_map(|(k, line)| Some((run.get(k.checked_sub(1)?)?.0, (*line).to_owned())))
                .collect();
            samples.push(Sample {
                file: file.to_owned(),
                lines,
            });
        }
        run.clear();
    }
    Ok(samples)
}

/// The `.rs` files under `dir` (relative to the repository root), recursively when `deep`, sorted.
fn rust_files(dir: &str, deep: bool) -> Vec<String> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        let entries = std::fs::read_dir(root().join(&dir)).unwrap_or_else(|e| panic!("{dir}: {e}"));
        for entry in entries {
            let entry = entry.unwrap_or_else(|e| panic!("{dir}: {e}"));
            let name = entry.file_name();
            let rel = format!("{dir}/{}", name.to_string_lossy());
            if entry.path().is_dir() {
                if deep {
                    dirs.push(rel);
                }
            } else if Path::new(&name).extension().is_some_and(|x| x == "rs") {
                found.push(rel);
            }
        }
    }
    found.sort();
    found
}

/// The samples of the tree, by source (the guides, the examples, `persia`'s doctests), and why a file could not be
/// read.
fn tree_samples() -> ([Vec<Sample>; 3], Vec<String>) {
    let mut unread = Vec::new();
    let mut guides = Vec::new();
    for page in doctested_pages() {
        let file = page.to_string_lossy().replace('\\', "/");
        let text = read(&file);
        for block in fences(&text) {
            if doctest(block.info).rust {
                let lines = block.lines.iter().map(|(n, line)| (*n, (*line).to_owned()));
                guides.push(Sample {
                    file: file.clone(),
                    lines: lines.collect(),
                });
            }
        }
    }
    let examples = rust_files("crates/persia/examples", false)
        .into_iter()
        .map(|file| {
            let text = read(&file);
            let lines = text
                .lines()
                .enumerate()
                .map(|(at, line)| (at + 1, line.to_owned()));
            Sample {
                lines: lines.collect(),
                file,
            }
        })
        .collect();
    let mut doctests = Vec::new();
    for file in rust_files("crates/persia/src", true) {
        match doc_samples(&file, &read(&file)) {
            Ok(samples) => doctests.extend(samples),
            Err(why) => unread.push(why),
        }
    }
    ([guides, examples, doctests], unread)
}

/// No sample of the guides, of `persia`'s examples or of `persia`'s doctests sets a timeout other than zero under
/// 5 seconds, or names a relaxation outcome under the default budget without an entry in [`EXCUSED`] (the module
/// docs have the rules and what they do not cover).
#[test]
fn samples_keep_to_the_clock_limits() {
    let (sources, mut found) = tree_samples();
    for (source, samples) in ["the guides", "persia's examples", "persia's doctests"]
        .iter()
        .zip(&sources)
    {
        assert!(
            !samples.is_empty(),
            "no sample read from {source}: {found:#?}"
        );
    }
    let samples: Vec<Sample> = sources.into_iter().flatten().collect();
    let report = check(&samples, EXCUSED);
    // Each form the rules look for is still one the samples write: after a renamed builder or key, a rule would
    // have nothing to read and would pass.
    assert!(
        report.typed_timeouts > 0,
        "no sample sets a timeout with `.timeout(...)`"
    );
    assert!(
        report.json_timeouts > 0,
        "no sample sets a timeout with `\"timeout_ms\"`"
    );
    assert!(
        report.budgeted > 0,
        "no sample names a relaxation outcome and sets the budget"
    );
    found.extend(report.found);
    assert!(found.is_empty(), "{found:#?}");
}

#[cfg(test)]
fn sample(file: &str, lines: &[&str]) -> Sample {
    let lines = lines
        .iter()
        .enumerate()
        .map(|(at, line)| (at + 1, (*line).to_owned()));
    Sample {
        file: file.to_owned(),
        lines: lines.collect(),
    }
}

#[test]
fn timeouts_are_zero_or_at_least_five_seconds() {
    // The floor is 5 seconds, and exactly 5 seconds passes; zero passes, and nothing between does.
    assert_eq!(TIMEOUT_FLOOR_MS, 5_000);
    for (ms, ok) in [
        (0, true),
        (1, false),
        (200, false),
        (4_999, false),
        (5_000, true),
        (60_000, true),
    ] {
        assert_eq!(allowed(ms), ok, "{ms} ms");
    }
    let read = |line: &str| timeouts(line);
    // The typed call, in the three forms the check reads.
    assert_eq!(
        read("let r = SearchRequest::new(\"a\").timeout(Duration::from_secs(5));"),
        [Ok(5_000)]
    );
    assert_eq!(read(".timeout(Duration::from_millis(200))"), [Ok(200)]);
    assert_eq!(
        read(".timeout( std::time::Duration::from_millis(5_000) )"),
        [Ok(5_000)]
    );
    assert_eq!(
        read("notes.search(&request.timeout(Duration::ZERO)).unwrap_err();"),
        [Ok(0)]
    );
    assert_eq!(read(".timeout(Duration::from_secs(0))"), [Ok(0)]);
    // The request JSON, in a raw string and in a plain one.
    assert_eq!(
        read(r##"search_json(r#"{"q": "hello", "timeout_ms": 5000}"#)?"##),
        [Ok(5_000)]
    );
    assert_eq!(
        read(r#"search_json("{\"q\": \"a\", \"timeout_ms\":200}")"#),
        [Ok(200)]
    );
    assert_eq!(read(r#"{"timeout_ms": 0, "q": "a"}"#), [Ok(0)]);
    // Two on a line are two.
    assert_eq!(
        read(r#"a.timeout(Duration::from_secs(4)); b(r"{"timeout_ms": 4999}")"#),
        [Ok(4_000), Ok(4_999)]
    );
    // What the check cannot read is refused with its text, not passed.
    for (line, text) in [
        (".timeout(limit)", "limit"),
        (
            ".timeout(Duration::from_secs_f64(5.0))",
            "Duration::from_secs_f64(5.0)",
        ),
        (
            ".timeout(Duration::from_secs(5) * 2)",
            "Duration::from_secs(5) * 2",
        ),
        (".timeout(Duration::from_secs(n))", "Duration::from_secs(n)"),
        (
            ".timeout(Duration::from_micros(5_000_000))",
            "Duration::from_micros(5_000_000)",
        ),
        (".timeout(", "an argument that does not end on the line"),
        (r#"format!(r"{{"timeout_ms": {ms}}}")"#, "{ms}}}\")"),
        (r#"{"timeout_ms": -1}"#, "-1}"),
        (r#"{"timeout_ms": 5000.5}"#, "5000.5}"),
        (r#"{"timeout_ms": "5s"}"#, "\"5s\"}"),
    ] {
        assert_eq!(read(line), [Err(text.to_owned())], "{line}");
    }
    // No timeout is set: a getter, other calls, the key named in prose or as an index.
    for line in [
        "assert_eq!(request.timeout(), None);",
        ".bind_budget(Duration::from_secs(5)).commit_interval(Duration::from_millis(1))",
        "rx.recv_timeout(Duration::from_millis(1))",
        "// `timeout_ms` in the request JSON, or \"timeout_ms\" as its key",
        r#"json["timeout_ms"]"#,
    ] {
        assert_eq!(read(line), [], "{line}");
    }

    // The rule over samples: each refused timeout is reported at its line, the allowed ones are counted.
    let samples = [sample(
        "page.md",
        &[
            ".timeout(Duration::from_secs(5))",
            r#"{"timeout_ms": 5000}"#,
            ".timeout(Duration::ZERO)",
            ".timeout(Duration::from_millis(200))",
            r#"{"timeout_ms": 4999}"#,
            ".timeout(limit)",
        ],
    )];
    let report = check(&samples, &[]);
    assert_eq!((report.typed_timeouts, report.json_timeouts), (4, 2));
    assert_eq!(report.found.len(), 3, "{:#?}", report.found);
    assert!(
        report.found[0].starts_with("page.md:4: a timeout of 200 ms"),
        "{:#?}",
        report.found
    );
    assert!(
        report.found[1].starts_with("page.md:5: a timeout of 4999 ms"),
        "{:#?}",
        report.found
    );
    assert!(
        report.found[2].starts_with("page.md:6: the timeout `limit`"),
        "{:#?}",
        report.found
    );
}

#[test]
fn outcomes_and_budgets_are_read_by_their_text() {
    assert_eq!(BUDGET_MS, 60_000);
    for line in [
        "assert_eq!(page.relaxation.level, level);",
        "let relaxation = notes.search(&request)?.relaxation;",
        "    .relaxation",
        "assert_eq!(relaxation.applied, [\"prefix\"]);",
        "assert_eq!(hit.level, RelaxLevel::Fuzzy);",
        // A comment that holds one counts.
        "// page.relaxation.level is the fuzzy level here",
    ] {
        assert!(names_outcome(line), "{line}");
    }
    for line in [
        "use persia::{Db, RelaxLevel, SearchRequest};",
        r##"r#"{"name": "notes", "relaxation": {"budget_ms": 60000}}"#,"##,
        "// the relaxation budget",
        "assert_eq!(page.hits.len(), 1);",
    ] {
        assert!(!names_outcome(line), "{line}");
    }
    for line in [
        r#""relaxation": {"budget_ms": 60000}}"#,
        r#"    # , "budget_ms": 60000"#,
        r#""{\"relax\": {\"budget_ms\":60000}}""#,
        "# let request = request.relax(RelaxOptions::default().budget_ms(60_000));",
        "RelaxOptions::default().budget_ms(60000)",
    ] {
        assert!(sets_budget(line), "{line}");
    }
    // Only the largest budget counts, written as a number, and not in a comment: a comment line (also a hidden
    // one), or a comment that follows code on its line.
    for line in [
        r#""relaxation": {"budget_ms": 6000}}"#,
        r#""relaxation": {"budget_ms": 600000}}"#,
        r#""relaxation": {"budget_ms": 50}}"#,
        "RelaxOptions::default().budget_ms(20)",
        "RelaxOptions::default().budget_ms(60_000 - 1)",
        "RelaxOptions::default().budget_ms(budget)",
        "// The largest budget_ms, so a slow machine does not cut the cascade",
        r#"    // "relaxation": {"budget_ms": 60000}}"#,
        "// let request = request.relax(RelaxOptions::default().budget_ms(60_000));",
        r#" # // "budget_ms": 60000"#,
        r#"let page = notes.search(&request)?; // "budget_ms": 60000"#,
    ] {
        assert!(!sets_budget(line), "{line}");
    }
}

#[test]
fn relaxation_outcomes_need_the_budget_or_an_entry() {
    const NONE: [String; 0] = [];
    let fuzzy = "assert_eq!(page.relaxation.level, RelaxLevel::Fuzzy);";
    let exact = "assert_eq!(page.relaxation.level, RelaxLevel::Exact);";
    let schema = r##"r#"{"name": "notes", "relaxation": {"budget_ms": 60000}}"#,"##;
    let entry = |file: &'static str, line: &'static str| Excused {
        file,
        line,
        reason: Reason::ExactLevel,
    };
    let found = |samples: &[Sample], excused: &[Excused]| check(samples, excused).found;

    // A sample that names an outcome sets the budget, on any of its lines.
    let budgeted = check(&[sample("a.md", &[schema, fuzzy, exact])], &[]);
    assert_eq!((budgeted.found.len(), budgeted.budgeted), (0, 1));
    // Without it, every naming line is reported at its line, and the other lines are not.
    let bare = found(&[sample("a.md", &["let x = 1;", fuzzy, "", exact])], &[]);
    assert_eq!(bare.len(), 2, "{bare:#?}");
    assert!(
        bare[0].starts_with(&format!("a.md:2: `{fuzzy}` names a relaxation outcome")),
        "{bare:#?}"
    );
    assert!(bare[1].starts_with("a.md:4: "), "{bare:#?}");
    // A sample that names none needs neither.
    assert_eq!(
        found(&[sample("a.md", &["assert_eq!(page.hits.len(), 1);"])], &[]),
        NONE
    );
    // A budget in one sample does not pass another.
    let two = [sample("a.md", &[schema, fuzzy]), sample("a.md", &[exact])];
    assert_eq!(found(&two, &[]).len(), 1);

    // The list excuses a line by its file and its trimmed text: that line only.
    let listed = [entry("a.md", exact)];
    let indented = format!("    {exact}");
    assert_eq!(found(&[sample("a.md", &[&indented])], &listed), NONE);
    let more = found(&[sample("a.md", &[exact, fuzzy])], &listed);
    assert_eq!(more.len(), 1, "{more:#?}");
    assert!(more[0].starts_with("a.md:2: "), "{more:#?}");
    // Another line of the file is not excused by it, and the entry is then one no line needs.
    let wrong = found(&[sample("a.md", &[fuzzy])], &listed);
    assert_eq!(wrong.len(), 2, "{wrong:#?}");
    assert!(wrong[0].starts_with("a.md:1: "), "{wrong:#?}");
    assert!(wrong[1].starts_with("EXCUSED lists "), "{wrong:#?}");
    // The same text in another file is not excused, and its entry is then one nothing needs.
    let other = found(&[sample("b.md", &[exact])], &listed);
    assert_eq!(other.len(), 2, "{other:#?}");
    assert!(other[0].starts_with("b.md:1: "), "{other:#?}");
    assert!(other[1].starts_with("EXCUSED lists "), "{other:#?}");

    // An entry excuses one line: the same text on a second line, of the sample or of another sample of the file,
    // needs a second entry.
    let twice = [
        sample("a.md", &[exact]),
        sample("a.md", &["let x = 1;", exact]),
    ];
    let second = found(&twice, &listed);
    assert_eq!(second.len(), 1, "{second:#?}");
    assert!(second[0].starts_with("a.md:2: "), "{second:#?}");
    let second = found(&[sample("a.md", &[exact, exact])], &listed);
    assert_eq!(second.len(), 1, "{second:#?}");
    assert!(second[0].starts_with("a.md:2: "), "{second:#?}");
    let both = [entry("a.md", exact), entry("a.md", exact)];
    assert_eq!(found(&twice, &both), NONE);
    assert_eq!(found(&[sample("a.md", &[exact, exact])], &both), NONE);

    // An entry no line needs fails: no such line, the line in a sample that sets the budget, or one entry more
    // than the lines with its text.
    let unneeded = |samples: &[Sample], excused: &[Excused]| {
        let found = found(samples, excused);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(
            found[0].starts_with(&format!("EXCUSED lists `{exact}` of a.md (ExactLevel)")),
            "{found:#?}"
        );
    };
    unneeded(&[], &listed);
    unneeded(
        &[sample("a.md", &["assert_eq!(page.hits.len(), 1);"])],
        &listed,
    );
    unneeded(&[sample("a.md", &[schema, exact])], &listed);
    unneeded(&[sample("a.md", &[exact])], &both);
}

#[test]
fn doc_comments_are_read_as_samples() {
    assert_eq!(doc_line("    /// let a = 1;"), Some(" let a = 1;"));
    assert_eq!(doc_line("//! ```"), Some(" ```"));
    assert_eq!(doc_line("///"), Some(""));
    assert_eq!(
        doc_line("    #[cfg_attr(feature = \"internal\", doc = \" ```\")]"),
        Some(" ```")
    );
    assert_eq!(doc_line("#![doc = \"text\"]"), Some("text"));
    for line in [
        "//// not a doc",
        "// a comment",
        "let a = 1; /// trailing",
        "#[derive(Debug)]",
        "",
    ] {
        assert_eq!(doc_line(line), None, "{line}");
    }

    let source = "\
//! The crate.
//!
//! ```
//! crate_level();
//! ```
//! ```text
//! not rust
//! ```

/// An item.
///
/// ```
/// let page = notes.search(&request)?;
/// # let hidden = 1;
/// ```
///
/// ```no_run
/// never_run();
/// ```
pub fn item() {}

impl Item {
    /// Gated on a feature.
    ///
    #[cfg_attr(feature = \"internal\", doc = \" ```\")]
    #[cfg_attr(not(feature = \"internal\"), doc = \" ```ignore\")]
    /// gated();
    /// ```
    pub fn gated() {}
}
";
    let samples = doc_samples("lib.rs", source).unwrap();
    let lines: Vec<Vec<(usize, &str)>> = samples
        .iter()
        .map(|s| {
            s.lines
                .iter()
                .map(|(n, line)| (*n, line.as_str()))
                .collect()
        })
        .collect();
    assert_eq!(
        lines,
        [
            vec![(4, " crate_level();")],
            vec![
                (13, " let page = notes.search(&request)?;"),
                (14, " # let hidden = 1;")
            ],
            // A block rustdoc compiles and does not run is a sample too.
            vec![(18, " never_run();")],
            // The second `cfg_attr` line is a line of the block the first opened.
            vec![(26, " ```ignore"), (27, " gated();")],
        ]
    );
    assert!(samples.iter().all(|s| s.file == "lib.rs"));

    // A block that does not close within its doc comment, and the forms the reader does not take, are refused.
    let open = doc_samples(
        "lib.rs",
        "/// Text.\n///\n/// ```\n/// code();\nfn item() {}\n",
    )
    .unwrap_err();
    assert_eq!(
        open,
        "lib.rs:1: a code block of this doc comment does not close before the comment ends"
    );
    // A closing fence alone, as a reader that skipped the `cfg_attr` lines would see it.
    let lone =
        doc_samples("lib.rs", "fn a() {}\n/// code();\n/// ```\nfn item() {}\n").unwrap_err();
    assert!(lone.starts_with("lib.rs:2: "), "{lone}");
    // The same at the end of the file, where no line follows the comment.
    assert!(doc_samples("lib.rs", "/// ```\n/// code();").is_err());
    for form in [
        "#[doc = include_str!(\"../README.md\")]",
        "/** A block comment. */",
        "/*! Inner. */",
    ] {
        let refused =
            doc_samples("lib.rs", &format!("fn a() {{}}\n{form}\nfn b() {{}}\n")).unwrap_err();
        assert_eq!(
            refused,
            "lib.rs:2: a doc comment form this check does not read"
        );
    }
    assert_eq!(doc_samples("lib.rs", "fn main() {}\n").unwrap(), []);
}
