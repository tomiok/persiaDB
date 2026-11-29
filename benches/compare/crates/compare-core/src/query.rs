//! Engine-neutral queries (BENCHMARKS.md §6.6, §7.3) and the seeded generator. Every query carries its ground
//! truth: the document it was built from. The same corpus and seed give the same file, byte for byte.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::corpus::Doc;
use crate::rng::Rng;
use crate::schema::{is_stopword, plain_words};

/// The query rows of the comparison. The kebab-case name is the row id in results and in DECISION.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// One word, scored.
    Term,
    /// Two or three words, all required.
    And,
    /// Two or three words, any of them (a disjunction).
    Or,
    /// Two adjacent words as a phrase, positions on.
    Phrase,
    /// One word and a hard `category` filter (not relaxed).
    Filtered,
    /// One word, sorted by `popularity` descending.
    Sorted,
    /// One word and a facet count over `category`.
    Facet,
    /// Two words from one document, one with a seeded edit; typo tolerance on.
    Typo,
    /// Two words of one document and a word no document holds with them: exact search finds nothing.
    Overconstrained,
    /// A judged MS MARCO dev query (relevance only, not timed).
    Relevance,
}

impl Kind {
    /// The timed rows, in report order.
    pub const TIMED: [Kind; 9] = [
        Kind::Term,
        Kind::And,
        Kind::Or,
        Kind::Phrase,
        Kind::Filtered,
        Kind::Sorted,
        Kind::Facet,
        Kind::Typo,
        Kind::Overconstrained,
    ];

    /// The row id.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Term => "term",
            Kind::And => "and",
            Kind::Or => "or",
            Kind::Phrase => "phrase",
            Kind::Filtered => "filtered",
            Kind::Sorted => "sorted",
            Kind::Facet => "facet",
            Kind::Typo => "typo",
            Kind::Overconstrained => "overconstrained",
            Kind::Relevance => "relevance",
        }
    }

    /// Rows whose point is what an engine does when the exact query fails: they run every relaxation variant of
    /// the engine (persia exact and relaxed, Tantivy plain and fuzzy, Meilisearch typo off and on).
    pub fn is_relaxing(self) -> bool {
        matches!(self, Kind::Typo | Kind::Overconstrained)
    }
}

/// A hard filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    /// `category == value`.
    Category(String),
}

/// A sort order other than score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortSpec {
    /// `popularity` descending.
    PopularityDesc,
}

/// The seeded edit of a typo query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Typo {
    /// The word as the source document has it.
    pub original: String,
    /// The word as the query has it.
    pub typoed: String,
    /// `substitute`, `delete`, `insert` or `transpose`.
    pub edit: String,
}

/// One relevance judgment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Qrel {
    /// Judged document id.
    pub id: String,
    /// Relevance grade (MS MARCO: 1).
    pub grade: u8,
}

/// One query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    /// Stable id: `<kind>-<n>`, or the MS MARCO query id for relevance.
    pub id: String,
    /// The row.
    pub kind: Kind,
    /// The words, lowercase, as the user typed them (not analyzed: each engine analyzes).
    pub words: Vec<String>,
    /// A hard filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Filter>,
    /// A sort other than score.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<SortSpec>,
    /// A facet field to count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facet: Option<String>,
    /// The document the query was built from (ground truth).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_doc: Option<String>,
    /// The edit, for typo queries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typo: Option<Typo>,
    /// Judgments, for relevance queries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qrels: Vec<Qrel>,
}

impl Query {
    /// The words joined by single spaces: the user text every engine receives (a phrase adds its own quotes).
    pub fn text(&self) -> String {
        self.words.join(" ")
    }
}

/// How many queries of each timed kind to generate.
#[derive(Debug, Clone, Copy)]
pub struct GenOptions {
    /// Generator seed (recorded in results).
    pub seed: u64,
    /// Queries per timed kind.
    pub per_kind: usize,
}

/// Generates the timed query set over `docs` (planted documents are never sources).
pub fn generate(docs: &[Doc], opts: GenOptions) -> Vec<Query> {
    let mut rng = Rng::new(opts.seed);
    let sources: Vec<(usize, Vec<Option<String>>)> = docs
        .iter()
        .enumerate()
        .filter(|(_, d)| !d.id.starts_with("planted-"))
        .map(|(i, d)| (i, plain_words(&d.fields.body)))
        .collect();
    let vocab = vocabulary(&sources);
    let mut out = Vec::new();
    for kind in Kind::TIMED {
        let mut made = 0usize;
        let mut attempts = 0usize;
        while made < opts.per_kind && attempts < opts.per_kind * 200 {
            attempts += 1;
            let Some((di, words)) = rng.pick(&sources) else {
                break;
            };
            let Some(doc) = docs.get(*di) else { continue };
            if let Some(mut q) = build(kind, doc, words, &sources, &vocab, &mut rng) {
                q.id = format!("{}-{made:05}", kind.name());
                out.push(q);
                made += 1;
            }
        }
    }
    reject_satisfiable_overconstrained(&mut out, &sources);
    out
}

/// Content words of a document: not stopwords, 4 to 14 letters.
fn content_words(words: &[Option<String>]) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    words
        .iter()
        .flatten()
        .filter(|w| (4..=14).contains(&w.len()) && !is_stopword(w))
        .filter(|w| seen.insert(w.as_str()))
        .map(String::as_str)
        .collect()
}

fn distinct_words(rng: &mut Rng, pool: &[&str], n: usize) -> Option<Vec<String>> {
    if pool.len() < n {
        return None;
    }
    let mut chosen = BTreeSet::new();
    while chosen.len() < n {
        chosen.insert(rng.below(pool.len()));
    }
    // Keep the document's order, so the text reads like the source.
    Some(
        chosen
            .into_iter()
            .filter_map(|i| pool.get(i).map(|w| (*w).to_owned()))
            .collect(),
    )
}

fn build(
    kind: Kind,
    doc: &Doc,
    words: &[Option<String>],
    sources: &[(usize, Vec<Option<String>>)],
    vocab: &HashMap<String, u32>,
    rng: &mut Rng,
) -> Option<Query> {
    let pool = content_words(words);
    let mut q = Query {
        id: String::new(),
        kind,
        words: Vec::new(),
        filter: None,
        sort: None,
        facet: None,
        source_doc: Some(doc.id.clone()),
        typo: None,
        qrels: Vec::new(),
    };
    match kind {
        Kind::Term => q.words = distinct_words(rng, &pool, 1)?,
        Kind::And | Kind::Or => {
            let n = 2 + rng.below(2);
            q.words = distinct_words(rng, &pool, n)?;
        }
        Kind::Phrase => q.words = adjacent_pair(words, rng)?,
        Kind::Filtered => {
            q.words = distinct_words(rng, &pool, 1)?;
            q.filter = Some(Filter::Category(doc.fields.category.clone()));
        }
        Kind::Sorted => {
            q.words = distinct_words(rng, &pool, 1)?;
            q.sort = Some(SortSpec::PopularityDesc);
        }
        Kind::Facet => {
            q.words = distinct_words(rng, &pool, 1)?;
            q.facet = Some("category".to_owned());
        }
        Kind::Typo => {
            let mut w = distinct_words(rng, &pool, 2)?;
            let target = (0..w.len())
                .rev()
                .find(|&i| w.get(i).is_some_and(|s| (5..=12).contains(&s.len())))?;
            let original = w.get(target)?.clone();
            let (typoed, edit) = inject_typo(&original, rng);
            if vocab.contains_key(&typoed) || typoed.len() < 4 {
                return None;
            }
            if let Some(slot) = w.get_mut(target) {
                slot.clone_from(&typoed);
            }
            q.words = w;
            q.typo = Some(Typo {
                original,
                typoed,
                edit: edit.to_owned(),
            });
        }
        Kind::Overconstrained => {
            let mut w = distinct_words(rng, &pool, 2)?;
            let (_, other) = rng.pick(sources)?;
            let extra = content_words(other)
                .into_iter()
                .find(|x| !w.iter().any(|y| y == x))?;
            w.push(extra.to_owned());
            q.words = w;
        }
        Kind::Relevance => return None,
    }
    Some(q)
}

fn adjacent_pair(words: &[Option<String>], rng: &mut Rng) -> Option<Vec<String>> {
    let pairs: Vec<(&String, &String)> = words
        .windows(2)
        .filter_map(|p| match p {
            [Some(a), Some(b)]
                if a != b && a.len() >= 3 && b.len() >= 3 && !is_stopword(a) && !is_stopword(b) =>
            {
                Some((a, b))
            }
            _ => None,
        })
        .collect();
    let (a, b) = rng.pick(&pairs)?;
    Some(vec![(*a).clone(), (*b).clone()])
}

/// One seeded edit, never at the first letter (where typos are rarest and prefix-based tolerance cannot help).
pub fn inject_typo(word: &str, rng: &mut Rng) -> (String, &'static str) {
    let mut c: Vec<u8> = word.bytes().collect();
    let pos = 1 + rng.below(c.len().saturating_sub(1).max(1));
    let letter = b"abcdefghijklmnopqrstuvwxyz"
        .get(rng.below(26))
        .copied()
        .unwrap_or(b'e');
    let edit = match rng.below(4) {
        0 => {
            let old = c.get(pos).copied();
            let new = if old == Some(letter) {
                if letter == b'z' { b'a' } else { letter + 1 }
            } else {
                letter
            };
            if let Some(x) = c.get_mut(pos) {
                *x = new;
            }
            "substitute"
        }
        1 if c.len() > 4 => {
            if pos < c.len() {
                c.remove(pos);
            }
            "delete"
        }
        2 => {
            c.insert(pos.min(c.len()), letter);
            "insert"
        }
        _ if pos + 1 < c.len() && c.get(pos) != c.get(pos + 1) => {
            c.swap(pos, pos + 1);
            "transpose"
        }
        _ => {
            c.insert(pos.min(c.len()), letter);
            "insert"
        }
    };
    (
        String::from_utf8(c).unwrap_or_else(|_| word.to_owned()),
        edit,
    )
}

fn vocabulary(sources: &[(usize, Vec<Option<String>>)]) -> HashMap<String, u32> {
    let mut v: HashMap<String, u32> = HashMap::new();
    for (_, words) in sources {
        for w in words.iter().flatten() {
            *v.entry(w.clone()).or_default() += 1;
        }
    }
    v
}

/// Drops over-constrained queries some document satisfies after all (by plain words; an engine's stemmer may still
/// join them, which the exact zero-result rate in the results shows).
fn reject_satisfiable_overconstrained(
    queries: &mut Vec<Query>,
    sources: &[(usize, Vec<Option<String>>)],
) {
    let wanted: BTreeSet<String> = queries
        .iter()
        .filter(|q| q.kind == Kind::Overconstrained)
        .flat_map(|q| q.words.iter().cloned())
        .collect();
    let mut postings: HashMap<&str, BTreeSet<usize>> = HashMap::new();
    for (di, words) in sources {
        for w in words.iter().flatten() {
            if wanted.contains(w) {
                postings.entry(w.as_str()).or_default().insert(*di);
            }
        }
    }
    let satisfiable = |q: &Query| {
        let mut sets = q.words.iter().map(|w| postings.get(w.as_str()));
        let Some(Some(first)) = sets.next() else {
            return false;
        };
        let mut acc: BTreeSet<usize> = first.clone();
        for s in sets {
            let Some(s) = s else { return false };
            acc = acc.intersection(s).copied().collect();
        }
        !acc.is_empty()
    };
    queries.retain(|q| q.kind != Kind::Overconstrained || !satisfiable(q));
    for (n, q) in queries
        .iter_mut()
        .filter(|q| q.kind == Kind::Overconstrained)
        .enumerate()
    {
        q.id = format!("overconstrained-{n:05}");
    }
}

/// Writes queries as JSONL.
pub fn write_queries(path: &Path, queries: &[Query]) -> Result<()> {
    let mut w =
        BufWriter::new(File::create(path).with_context(|| format!("create {}", path.display()))?);
    for q in queries {
        serde_json::to_writer(&mut w, q)?;
        w.write_all(b"\n")?;
    }
    w.flush()?;
    Ok(())
}

/// Reads queries written by [`write_queries`].
pub fn read_queries(path: &Path) -> Result<Vec<Query>> {
    let f = File::open(path).with_context(|| format!("open queries {}", path.display()))?;
    let mut out = Vec::new();
    for (i, line) in BufReader::new(f).lines().enumerate() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        out.push(serde_json::from_str(&line).with_context(|| format!("query line {}", i + 1))?);
    }
    Ok(out)
}

/// Relevance query text: letters, digits, apostrophes and spaces only. MS MARCO questions hold `?`, `-`, `:` and
/// quotes that some engines read as syntax (persia's `-word`, `field:`; Meilisearch's quotes). The cleaned text is
/// produced once, here, and every engine gets the same string (BENCHMARKS.md §6.6).
pub fn clean_query_text(raw: &str) -> Vec<String> {
    raw.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::tiny_corpus;

    #[test]
    fn same_seed_same_queries() {
        let docs = tiny_corpus();
        let a = generate(
            &docs,
            GenOptions {
                seed: 11,
                per_kind: 20,
            },
        );
        let b = generate(
            &docs,
            GenOptions {
                seed: 11,
                per_kind: 20,
            },
        );
        assert_eq!(a, b);
        let c = generate(
            &docs,
            GenOptions {
                seed: 12,
                per_kind: 20,
            },
        );
        assert_ne!(a, c);
    }

    #[test]
    fn every_query_holds_its_ground_truth() {
        let docs = tiny_corpus();
        let qs = generate(
            &docs,
            GenOptions {
                seed: 3,
                per_kind: 20,
            },
        );
        for kind in Kind::TIMED {
            assert!(qs.iter().any(|q| q.kind == kind), "no {kind:?} query");
        }
        for q in &qs {
            let src = q.source_doc.as_deref().unwrap();
            let doc = docs.iter().find(|d| d.id == src).unwrap();
            let words: Vec<String> = plain_words(&doc.fields.body)
                .into_iter()
                .flatten()
                .collect();
            match q.kind {
                Kind::Typo => {
                    let t = q.typo.as_ref().unwrap();
                    assert!(words.contains(&t.original));
                    assert!(!words.contains(&t.typoed));
                    assert!(q.words.contains(&t.typoed));
                }
                Kind::Overconstrained => {
                    assert_eq!(
                        q.words.iter().filter(|w| words.contains(w)).count(),
                        2,
                        "{q:?}"
                    );
                }
                Kind::Phrase => {
                    let joined = format!(" {} ", words.join(" "));
                    assert!(joined.contains(&format!(" {} ", q.text())), "{q:?}");
                }
                _ => assert!(q.words.iter().all(|w| words.contains(w)), "{q:?}"),
            }
            if let Some(Filter::Category(c)) = &q.filter {
                assert_eq!(c, &doc.fields.category);
            }
        }
    }

    #[test]
    fn overconstrained_queries_match_no_document() {
        let docs = tiny_corpus();
        let qs = generate(
            &docs,
            GenOptions {
                seed: 5,
                per_kind: 30,
            },
        );
        for q in qs.iter().filter(|q| q.kind == Kind::Overconstrained) {
            for d in &docs {
                let words: Vec<String> =
                    plain_words(&d.fields.body).into_iter().flatten().collect();
                assert!(
                    !q.words.iter().all(|w| words.contains(w)),
                    "{} matches {q:?}",
                    d.id
                );
            }
        }
    }

    #[test]
    fn typos_change_the_word_once() {
        let mut rng = Rng::new(9);
        for w in ["electricity", "castle", "photosynthesis", "kitten"] {
            for _ in 0..50 {
                let (t, _) = inject_typo(w, &mut rng);
                assert_ne!(t, w);
                assert_eq!(t.as_bytes().first(), w.as_bytes().first());
                assert!(t.len().abs_diff(w.len()) <= 1);
            }
        }
    }

    #[test]
    fn query_text_is_cleaned_once() {
        assert_eq!(
            clean_query_text("what is a -thermo:couple?"),
            ["what", "is", "a", "thermo", "couple"]
        );
        assert_eq!(clean_query_text("\"Héllo\" world's"), ["héllo", "world's"]);
    }

    #[test]
    fn queries_round_trip_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("q.jsonl");
        let qs = generate(
            &tiny_corpus(),
            GenOptions {
                seed: 1,
                per_kind: 5,
            },
        );
        write_queries(&p, &qs).unwrap();
        assert_eq!(read_queries(&p).unwrap(), qs);
    }
}
