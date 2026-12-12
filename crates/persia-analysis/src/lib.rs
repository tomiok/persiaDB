//! Text analysis for Persia DB: tokenizers, normalizers, stemmers, analyzers (SPEC §6.3).
//!
//! A tokenizer splits text into [`Token`]s that carry their byte span in the source text and their position in
//! the token stream (SPEC §6.3.1):
//!
//! ```
//! use persia_analysis::{TokenStream, StandardTokenizer, Tokenizer};
//!
//! let mut tokens = TokenStream::new();
//! StandardTokenizer.tokenize("Don't panic, 42!", &mut tokens);
//! let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
//! assert_eq!(texts, ["Don't", "panic", "42"]);
//! assert_eq!((tokens[1].start, tokens[1].end, tokens[1].position), (6, 11, 1));
//! ```
#![forbid(unsafe_code)]
// Offsets come from user text: arithmetic must be checked (ROADMAP 1.1.5).
#![deny(clippy::arithmetic_side_effects)]
#![cfg_attr(test, allow(clippy::arithmetic_side_effects))]

mod analyzer;
mod apostrophe;
mod char_filter;
mod elision;
mod fold;
mod length;
mod lowercase;
mod nfkc;
mod ngram;
mod registry;
mod scratch;
mod standard;
mod stem;
mod stop;
mod synonyms;
mod token;
mod token_stream;
mod unicode;
mod whitespace;

pub use analyzer::{Analyzer, AnalyzerBuilder, QueryAnalysis};
pub use apostrophe::ApostropheFilter;
pub use char_filter::{CharFilter, CharFilterOutput};
pub use elision::{ElisionFilter, FRENCH_ELISIONS, ITALIAN_ELISIONS};
pub use fold::FoldingFilter;
pub use length::{DEFAULT_MAX_TOKEN_LEN, LengthPolicy, TokenLengthGuard};
pub use lowercase::LowercaseFilter;
pub use nfkc::NfkcFilter;
pub use ngram::EdgeNgramFilter;
pub use registry::{
    AnalyzerRegistry, BUILTIN_ANALYZERS, BuiltinAnalyzer, DEFAULT_ANALYZER, RegisterError,
    builtin_analyzer, current_builtin_version, is_analyzer_name,
};
pub use scratch::Scratch;
pub use standard::StandardTokenizer;
pub use stem::{
    EnglishStemmer, FrenchStemmer, GermanStemmer, ItalianStemmer, PortugueseStemmer,
    SpanishStemmer, Stemmer, StemmerFilter,
};
pub use stop::{
    ENGLISH_STOPWORDS, FRENCH_STOPWORDS, GERMAN_STOPWORDS, ITALIAN_STOPWORDS, PORTUGUESE_STOPWORDS,
    SPANISH_STOPWORDS, StopwordFilter,
};
pub use synonyms::{DEFAULT_SYNONYM_EXPANSIONS, SynonymMap, SynonymMatch};
pub use token::{Token, TokenFilter, Tokenizer};
pub use token_stream::TokenStream;
pub use unicode::{UNICODE_TABLES, UNICODE_VERSION, unicode_tables_warning};
pub use whitespace::{KeywordTokenizer, WhitespaceTokenizer};
