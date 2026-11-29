//! The one schema and analyzer definition every adapter maps onto its engine (BENCHMARKS.md §3.1). Each adapter
//! states, in its knob table, how close its mapping comes; EQUIVALENCE.md collects them.

use serde::Serialize;

/// The shared analyzer: what each engine is asked to do to `body`, at index and at query time.
#[derive(Debug, Clone, Serialize)]
pub struct AnalyzerDef {
    /// Word segmentation. Persia `en@1` uses UAX#29 (SPEC §6.3.1); engines without it use their closest tokenizer.
    pub tokenizer: &'static str,
    /// Applied before stopwords and stemming.
    pub lowercase: bool,
    /// Exactly persia `en@1`'s list (`persia_analysis::ENGLISH_STOPWORDS`), given verbatim to every engine.
    pub stopwords: &'static [&'static str],
    /// Snowball English (Porter2) on every engine that has a stemmer.
    pub stemmer: &'static str,
    /// Diacritics folded to ASCII after stemming (persia `fold`, Tantivy `AsciiFoldingFilter`).
    pub ascii_fold: bool,
    /// Tokens longer than this many bytes are cut (persia `guard`) or dropped (Tantivy `RemoveLongFilter`).
    pub max_token_bytes: usize,
}

/// The analyzer of the comparison: persia's `en@1` chain (SPEC §6.3.3).
pub const ANALYZER: AnalyzerDef = AnalyzerDef {
    tokenizer: "unicode-words (UAX#29)",
    lowercase: true,
    stopwords: persia_analysis::ENGLISH_STOPWORDS,
    stemmer: "snowball-english (porter2)",
    ascii_fold: true,
    max_token_bytes: 255,
};

/// The schema every engine indexes.
#[derive(Debug, Clone, Serialize)]
pub struct SchemaDef {
    /// `(name, type, options)` per field.
    pub fields: &'static [(&'static str, &'static str, &'static str)],
}

/// The schema of the canonical corpus ([`crate::corpus::Fields`]).
pub const SCHEMA: SchemaDef = SchemaDef {
    fields: &[
        ("id", "string id", "stored, unique"),
        (
            "body",
            "text",
            "shared analyzer, positions, stored, BM25 k1=1.2 b=0.75",
        ),
        ("category", "keyword", "filter, facet"),
        ("year", "i64", "range filter"),
        ("popularity", "i64", "sort"),
    ],
};

/// The result window of every query row (`k` in BENCHMARKS.md §7.3), the same for every engine.
pub const K: usize = 10;

/// Whitespace-separated words of `text`, lowercased, in order. A word that is not pure ASCII letters is `None`, so
/// callers that need adjacency (phrases) do not join words across punctuation, digits or symbols, where tokenizers
/// may disagree.
pub fn plain_words(text: &str) -> Vec<Option<String>> {
    text.split_whitespace()
        .map(|w| {
            w.bytes()
                .all(|b| b.is_ascii_alphabetic())
                .then(|| w.to_ascii_lowercase())
        })
        .collect()
}

/// Whether `w` is on the shared stopword list.
pub fn is_stopword(w: &str) -> bool {
    ANALYZER.stopwords.binary_search(&w).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwords_are_sorted_for_binary_search() {
        assert!(ANALYZER.stopwords.windows(2).all(|w| w[0] < w[1]));
        assert!(is_stopword("the"));
        assert!(!is_stopword("fox"));
    }

    #[test]
    fn plain_words_break_on_non_letters() {
        assert_eq!(
            plain_words("The fox, jumps 3 times"),
            vec![
                Some("the".into()),
                None,
                Some("jumps".into()),
                None,
                Some("times".into())
            ]
        );
    }
}
