//! The canonical corpus every adapter reads (BENCHMARKS.md §6.6): JSONL, one document per line,
//! `{"id": "...", "fields": {"body": "...", "category": "...", "year": 2001, "popularity": 17}}`.
//!
//! `body` is the source text. `category`, `year` and `popularity` are synthetic, derived from the id alone
//! ([`synthetic_fields`]), so filtered, sorted and facet workloads have the same values on every engine and every
//! run. MS MARCO has no such fields; the manifest says they are synthetic.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::rng::mix;

/// The facet and filter values of `category`. Twelve, so a category filter selects about 1/12 of the corpus.
pub const CATEGORIES: [&str; 12] = [
    "arts", "business", "food", "games", "health", "history", "home", "law", "nature", "science",
    "sports", "travel",
];

/// One canonical document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doc {
    /// Stable across engines (BENCHMARKS.md §6.6).
    pub id: String,
    /// The schema's fields.
    pub fields: Fields,
}

/// The fields of the shared schema ([`crate::schema`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    /// Analyzed text, positions on, stored.
    pub body: String,
    /// Keyword: filter and facet.
    pub category: String,
    /// Integer: range filter.
    pub year: i64,
    /// Integer: sort key.
    pub popularity: i64,
}

impl Doc {
    /// A document whose synthetic fields come from its id.
    pub fn new(id: impl Into<String>, body: impl Into<String>) -> Self {
        let id = id.into();
        let fields = synthetic_fields(&id, body.into());
        Self { id, fields }
    }
}

/// `category`, `year` and `popularity` as a function of the id: a stable hash, never the read order.
pub fn synthetic_fields(id: &str, body: String) -> Fields {
    let h = mix(fnv1a(id.as_bytes()));
    let category = CATEGORIES
        .get(usize::try_from(h % 12).unwrap_or(0))
        .copied()
        .unwrap_or("arts")
        .to_owned();
    let year = 1990 + i64::try_from((h >> 8) % 36).unwrap_or(0);
    // Skewed like real popularity: most documents low, a few high.
    let popularity = i64::try_from(((h >> 16) % 1000).pow(2) / 1000).unwrap_or(0);
    Fields {
        body,
        category,
        year,
        popularity,
    }
}

/// FNV-1a over bytes: a stable string hash to seed [`mix`] with.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Streams a corpus file in batches, so neither the harness nor the measured process holds the whole corpus.
#[derive(Debug)]
pub struct CorpusReader {
    lines: std::io::Lines<BufReader<File>>,
    line: usize,
}

impl CorpusReader {
    /// Opens `path`.
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("open corpus {}", path.display()))?;
        Ok(Self {
            lines: BufReader::with_capacity(1 << 20, file).lines(),
            line: 0,
        })
    }

    /// Up to `n` documents; empty at the end.
    pub fn batch(&mut self, n: usize) -> Result<Vec<Doc>> {
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let Some(line) = self.lines.next() else { break };
            self.line += 1;
            let line = line?;
            if line.is_empty() {
                continue;
            }
            let doc: Doc = serde_json::from_str(&line)
                .with_context(|| format!("corpus line {}", self.line))?;
            out.push(doc);
        }
        Ok(out)
    }

    /// Every document (tests and small corpora only).
    pub fn read_all(path: &Path) -> Result<Vec<Doc>> {
        let mut r = Self::open(path)?;
        let mut all = Vec::new();
        loop {
            let b = r.batch(10_000)?;
            if b.is_empty() {
                return Ok(all);
            }
            all.extend(b);
        }
    }
}

/// Writes documents as canonical JSONL.
pub fn write_jsonl<'a>(path: &Path, docs: impl IntoIterator<Item = &'a Doc>) -> Result<u64> {
    let mut w =
        BufWriter::new(File::create(path).with_context(|| format!("create {}", path.display()))?);
    let mut n = 0u64;
    for d in docs {
        serde_json::to_writer(&mut w, d)?;
        w.write_all(b"\n")?;
        n += 1;
    }
    w.flush()?;
    Ok(n)
}

/// Lowercase hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(buf.get(..n).unwrap_or_default());
    }
    Ok(hex(&h.finalize()))
}

/// Lowercase hex of bytes.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Checks `path` against an expected SHA-256 and refuses on a mismatch (BENCHMARKS.md §6.5).
pub fn verify_sha256(path: &Path, expected: &str) -> Result<()> {
    let got = sha256_file(path)?;
    if got != expected {
        bail!(
            "checksum mismatch for {}: expected {expected}, got {got}",
            path.display()
        );
    }
    Ok(())
}

/// Planted documents (BENCHMARKS.md §3.2 layer 2): each holds one token that no other document holds, so an exact
/// query for it must return exactly that document. The tokens are consonants only: no stemmer has a vowel region
/// to strip in them, no stopword list holds them, and every tokenizer keeps them whole.
pub fn planted_docs(count: usize) -> Vec<(Doc, String)> {
    (0..count)
        .map(|i| {
            let token = planted_token(i);
            let body = format!(
                "Planted correctness document {i}. The marker {token} appears in this passage and nowhere else."
            );
            (Doc::new(format!("planted-{i:04}"), body), token)
        })
        .collect()
}

/// The `i`-th planted token: `qz` and eight consonants from a stable hash of `i`.
pub fn planted_token(i: usize) -> String {
    const LETTERS: &[u8] = b"bcdfghjkmnpqrstvwxz";
    let mut h = mix(0x5045_5253_4941 ^ i as u64);
    let mut s = String::from("qz");
    for _ in 0..8 {
        let idx = usize::try_from(h % LETTERS.len() as u64).unwrap_or(0);
        s.push(char::from(*LETTERS.get(idx).unwrap_or(&b'x')));
        h /= LETTERS.len() as u64;
    }
    s
}

/// A small built-in corpus for smoke tests: varied English sentences plus planted documents. Generated, not
/// committed (CLAUDE.md: no large fixtures), and the same on every run.
pub fn tiny_corpus() -> Vec<Doc> {
    const SENTENCES: &[&str] = &[
        "The quick brown fox jumps over the lazy dog near the river bank",
        "Solar panels convert sunlight into electricity for homes and businesses",
        "Ancient Roman engineers built aqueducts that carried water across valleys",
        "A balanced diet includes vegetables, fruit, whole grains and lean protein",
        "The stock market reacted sharply to the central bank interest rate decision",
        "Mountain hiking trails offer scenic views of glaciers and alpine lakes",
        "Photosynthesis allows plants to store energy from light as chemical sugar",
        "The football team celebrated their championship victory with fans downtown",
        "Medieval castles were defended by thick stone walls and deep moats",
        "Regular exercise improves heart health and reduces the risk of diabetes",
        "The museum opened a new exhibition of impressionist paintings and sculpture",
        "Volcanic eruptions release ash and gases high into the atmosphere",
        "Electric vehicles require charging stations along major highways",
        "The court ruled that the contract was invalid under consumer protection law",
        "Coffee beans are roasted at high temperatures to develop their flavor",
        "Migratory birds travel thousands of kilometers between breeding grounds",
    ];
    let mut docs: Vec<Doc> = (0..240)
        .map(|i| {
            let a = SENTENCES
                .get(i % SENTENCES.len())
                .copied()
                .unwrap_or_default();
            let b = SENTENCES
                .get((i * 7 + 3) % SENTENCES.len())
                .copied()
                .unwrap_or_default();
            Doc::new(
                format!("tiny-{i:04}"),
                format!("{a}. {b}. Passage number {i}."),
            )
        })
        .collect();
    docs.extend(planted_docs(8).into_iter().map(|(d, _)| d));
    docs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_fields_depend_on_the_id_only() {
        let a = Doc::new("42", "x");
        let b = Doc::new("42", "y");
        assert_eq!(a.fields.category, b.fields.category);
        assert_eq!(a.fields.year, b.fields.year);
        assert_eq!(a.fields.popularity, b.fields.popularity);
        assert!((1990..2026).contains(&a.fields.year));
        assert!(CATEGORIES.contains(&a.fields.category.as_str()));
    }

    #[test]
    fn planted_tokens_are_distinct_and_consonants_only() {
        let tokens: Vec<String> = (0..1000).map(planted_token).collect();
        let set: std::collections::BTreeSet<&String> = tokens.iter().collect();
        assert_eq!(set.len(), tokens.len());
        for t in &tokens {
            assert!(t.bytes().all(|b| !b"aeiouy".contains(&b)), "{t}");
            assert_eq!(t.len(), 10);
        }
    }

    #[test]
    fn jsonl_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.jsonl");
        let docs = tiny_corpus();
        assert_eq!(write_jsonl(&p, &docs).unwrap(), docs.len() as u64);
        assert_eq!(CorpusReader::read_all(&p).unwrap(), docs);
        let sum = sha256_file(&p).unwrap();
        verify_sha256(&p, &sum).unwrap();
        assert!(verify_sha256(&p, &"0".repeat(64)).is_err());
    }
}
