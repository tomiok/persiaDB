//! The built-in analyzers and the registry that looks analyzers up by name and version (SPEC §6.3, §6.3.3).

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::analyzer::Analyzer;
use crate::{
    ApostropheFilter, ElisionFilter, EnglishStemmer, FoldingFilter, FrenchStemmer, GermanStemmer,
    ItalianStemmer, KeywordTokenizer, LowercaseFilter, NfkcFilter, PortugueseStemmer,
    SpanishStemmer, StandardTokenizer, StemmerFilter, StopwordFilter, TokenLengthGuard,
    WhitespaceTokenizer,
};

/// A built-in analyzer version (SPEC §6.3.3): one entry of [`BUILTIN_ANALYZERS`].
///
/// ```
/// use persia_analysis::{BUILTIN_ANALYZERS, BuiltinAnalyzer, DEFAULT_ANALYZER};
///
/// let standard = BuiltinAnalyzer { name: DEFAULT_ANALYZER, version: 1 };
/// assert!(BUILTIN_ANALYZERS.contains(&standard));
/// assert!(BUILTIN_ANALYZERS.iter().any(|a| a.name == "en"));
/// // Listed ascending by name, then version.
/// assert!(BUILTIN_ANALYZERS.windows(2).all(|pair| pair[0] < pair[1]));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuiltinAnalyzer {
    /// The analyzer's name, as a schema names it.
    pub name: &'static str,
    /// The version; versions start at 1.
    pub version: u32,
}

/// Every built-in analyzer version, ascending by name, then version. A version, once released, is never removed and
/// its chain (tokenizer and filters) never changes, so an index built with it analyzes queries the way it was built
/// (SPEC §6.3). The Unicode tables are not part of the chain: every version runs on the tables of the build. A
/// Unicode version bump that changes an analyzer's output gives it a new version, and the version it supersedes
/// stays listed; each current version has a fingerprint in `tests/unicode_fingerprints.rs` (SPEC §6.3.1, ADR-0025).
///
/// Version 2 of `de`, `en`, `es`, `fr`, `it`, `pt` and `standard` is the move to Unicode 18.0.0 (ROADMAP 10.5.19):
/// the chain of version 1, whose output the new tables change. Version 1 stays listed for the fields indexed with it,
/// and in this build it runs on the 18.0.0 tables too, so for text with characters first assigned in Unicode 18.0 its
/// output differs from a build on 17.0.0 until the collection is indexed again (SPEC §6.3.1). `keyword` and
/// `whitespace` did not move.
pub const BUILTIN_ANALYZERS: &[BuiltinAnalyzer] = &[
    BuiltinAnalyzer {
        name: "de",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "de",
        version: 2,
    },
    BuiltinAnalyzer {
        name: "en",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "en",
        version: 2,
    },
    BuiltinAnalyzer {
        name: "es",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "es",
        version: 2,
    },
    BuiltinAnalyzer {
        name: "fr",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "fr",
        version: 2,
    },
    BuiltinAnalyzer {
        name: "it",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "it",
        version: 2,
    },
    BuiltinAnalyzer {
        name: "keyword",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "pt",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "pt",
        version: 2,
    },
    BuiltinAnalyzer {
        name: "standard",
        version: 1,
    },
    BuiltinAnalyzer {
        name: "standard",
        version: 2,
    },
    BuiltinAnalyzer {
        name: "whitespace",
        version: 1,
    },
];

/// The analyzer a text field gets when it names none (SPEC §6.2.2).
pub const DEFAULT_ANALYZER: &str = "standard";

/// Whether `name` has the shape every analyzer name has, built-in or registered: `[a-z][a-z0-9_-]*` (SPEC §6.3.3).
///
/// A build that lacks an analyzer of this shape reads a schema naming it as written by a newer build or with an
/// analyzer to register, never as corrupt (SPEC §6.2.2), so [`AnalyzerRegistry::register`] accepts no other name.
///
/// ```
/// use persia_analysis::is_analyzer_name;
///
/// assert!(is_analyzer_name("en") && is_analyzer_name("my-prefix_2"));
/// assert!(!is_analyzer_name("Mine") && !is_analyzer_name("2nd") && !is_analyzer_name("a@b"));
/// ```
pub fn is_analyzer_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The current (highest) version of built-in analyzer `name`, or `None` if there is no such analyzer.
pub fn current_builtin_version(name: &str) -> Option<u32> {
    BUILTIN_ANALYZERS
        .iter()
        .filter(|a| a.name == name)
        .map(|a| a.version)
        .max()
}

/// Version `version` of built-in analyzer `name` (SPEC §6.3.3), or `None` if it does not exist.
///
/// ```
/// use persia_analysis::{builtin_analyzer, TokenStream};
///
/// let es = builtin_analyzer("es", 1).ok_or("no es@1")?;
/// let mut tokens = TokenStream::new();
/// es.analyze("Los años de las canciones", &mut tokens);
/// let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
/// assert_eq!(texts, ["años", "cancion"]);
/// # Ok::<(), &str>(())
/// ```
pub fn builtin_analyzer(name: &str, version: u32) -> Option<Analyzer> {
    // Each arm is the chain of the released versions it names: never edit a chain, add a version instead (SPEC §6.3).
    // Versions that differ only by the Unicode tables their release was built on share an arm, as a build has one set
    // of tables (ADR-0025 decisions 2 and 3).
    let analyzer = match (name, version) {
        ("standard", 1 | 2) => Analyzer::builder(StandardTokenizer)
            .filter(NfkcFilter)
            .filter(LowercaseFilter)
            .filter(TokenLengthGuard::default()),
        ("keyword", 1) => Analyzer::builder(KeywordTokenizer).filter(TokenLengthGuard::default()),
        ("whitespace", 1) => {
            Analyzer::builder(WhitespaceTokenizer).filter(TokenLengthGuard::default())
        }
        ("en", 1 | 2) => Analyzer::builder(StandardTokenizer)
            .filter(NfkcFilter)
            .filter(LowercaseFilter)
            .filter(ApostropheFilter)
            .filter(StopwordFilter::english())
            .filter(StemmerFilter::new(EnglishStemmer))
            .filter(FoldingFilter::default())
            .filter(TokenLengthGuard::default()),
        ("es", 1 | 2) => Analyzer::builder(StandardTokenizer)
            .filter(NfkcFilter)
            .filter(LowercaseFilter)
            .filter(StopwordFilter::spanish())
            .filter(StemmerFilter::new(SpanishStemmer))
            .filter(FoldingFilter::preserving(['ñ']))
            .filter(TokenLengthGuard::default()),
        ("pt", 1 | 2) => Analyzer::builder(StandardTokenizer)
            .filter(NfkcFilter)
            .filter(LowercaseFilter)
            .filter(StopwordFilter::portuguese())
            .filter(StemmerFilter::new(PortugueseStemmer))
            .filter(FoldingFilter::default())
            .filter(TokenLengthGuard::default()),
        ("fr", 1 | 2) => Analyzer::builder(StandardTokenizer)
            .filter(NfkcFilter)
            .filter(LowercaseFilter)
            .filter(ApostropheFilter)
            .filter(ElisionFilter::french())
            .filter(StopwordFilter::french())
            .filter(StemmerFilter::new(FrenchStemmer))
            .filter(FoldingFilter::default())
            .filter(TokenLengthGuard::default()),
        ("de", 1 | 2) => Analyzer::builder(StandardTokenizer)
            .filter(NfkcFilter)
            .filter(LowercaseFilter)
            .filter(ApostropheFilter)
            .filter(StopwordFilter::german())
            .filter(StemmerFilter::new(GermanStemmer))
            .filter(FoldingFilter::default())
            .filter(TokenLengthGuard::default()),
        ("it", 1 | 2) => Analyzer::builder(StandardTokenizer)
            .filter(NfkcFilter)
            .filter(LowercaseFilter)
            .filter(ApostropheFilter)
            .filter(ElisionFilter::italian())
            .filter(StopwordFilter::italian())
            .filter(StemmerFilter::new(ItalianStemmer))
            .filter(FoldingFilter::default())
            .filter(TokenLengthGuard::default()),
        _ => return None,
    };
    Some(analyzer.build())
}

/// Analyzers by name and version (SPEC §6.3).
///
/// A schema names an analyzer as `name@version` (SPEC §6.2.2); the registry resolves that name to the pipeline, so
/// every segment of a field is indexed, and every query on it analyzed, by the same version.
///
/// ```
/// use persia_analysis::{AnalyzerRegistry, TokenStream};
///
/// let registry = AnalyzerRegistry::builtin();
/// assert_eq!(registry.current_version("en"), Some(2));
/// assert!(registry.get("en", 1).is_some());
/// assert!(registry.get("en", 999).is_none());
/// ```
#[derive(Debug, Clone, Default)]
pub struct AnalyzerRegistry {
    /// Per name, its versions.
    analyzers: BTreeMap<String, BTreeMap<u32, Arc<Analyzer>>>,
}

/// [`AnalyzerRegistry::register`] refused an analyzer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegisterError {
    /// The name is not of the shape `[a-z][a-z0-9_-]*` ([`is_analyzer_name`]): a build without the analyzer could not
    /// tell a schema naming it from a corrupt one (SPEC §6.2.2).
    #[error("invalid analyzer name {0:?}")]
    InvalidName(String),
    /// The name is a built-in analyzer's: its versions, released or future, are defined by this crate alone.
    #[error("analyzer name {0:?} is reserved for a built-in analyzer")]
    Reserved(String),
    /// Versions start at 1.
    #[error("analyzer {0:?}: version 0 is invalid")]
    InvalidVersion(String),
    /// The registry already has this name and version; a version never changes once used.
    #[error("analyzer {name}@{version} is already registered")]
    Exists {
        /// The analyzer's name.
        name: String,
        /// The version.
        version: u32,
    },
}

impl AnalyzerRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry holding every version of every built-in analyzer ([`BUILTIN_ANALYZERS`]).
    pub fn builtin() -> Self {
        Self::new().with_builtins()
    }

    /// This registry with every built-in analyzer version it lacks added: what a database opens with, so a schema
    /// can always name the built-ins whatever registry the caller gives (SPEC §6.2.2). [`Self::register`] refuses
    /// built-in names, so nothing registered is replaced.
    ///
    /// ```
    /// use persia_analysis::{Analyzer, AnalyzerRegistry, WhitespaceTokenizer};
    ///
    /// let mut mine = AnalyzerRegistry::new();
    /// mine.register("mine", 1, Analyzer::builder(WhitespaceTokenizer).build())?;
    /// let all = mine.with_builtins();
    /// assert!(all.get("mine", 1).is_some() && all.get("standard", 1).is_some());
    /// # Ok::<(), persia_analysis::RegisterError>(())
    /// ```
    #[must_use]
    pub fn with_builtins(mut self) -> Self {
        for a in BUILTIN_ANALYZERS {
            let versions = self.analyzers.entry(a.name.to_owned()).or_default();
            if versions.contains_key(&a.version) {
                continue;
            }
            if let Some(analyzer) = builtin_analyzer(a.name, a.version) {
                versions.insert(a.version, Arc::new(analyzer));
            }
        }
        self
    }

    /// Adds `analyzer` as version `version` of `name`.
    ///
    /// # Errors
    /// [`RegisterError`] if the name is not of the shape `[a-z][a-z0-9_-]*` ([`is_analyzer_name`]), or is a built-in
    /// analyzer's (any version: a built-in name never means another chain, SPEC §6.3), the version is 0, or the name
    /// and version are taken.
    pub fn register(
        &mut self,
        name: &str,
        version: u32,
        analyzer: Analyzer,
    ) -> Result<(), RegisterError> {
        if !is_analyzer_name(name) {
            return Err(RegisterError::InvalidName(name.to_owned()));
        }
        if current_builtin_version(name).is_some() {
            return Err(RegisterError::Reserved(name.to_owned()));
        }
        if version == 0 {
            return Err(RegisterError::InvalidVersion(name.to_owned()));
        }
        let versions = self.analyzers.entry(name.to_owned()).or_default();
        if versions.contains_key(&version) {
            return Err(RegisterError::Exists {
                name: name.to_owned(),
                version,
            });
        }
        versions.insert(version, Arc::new(analyzer));
        Ok(())
    }

    /// Version `version` of `name`, if registered.
    pub fn get(&self, name: &str, version: u32) -> Option<&Arc<Analyzer>> {
        self.analyzers.get(name)?.get(&version)
    }

    /// The highest registered version of `name`.
    pub fn current_version(&self, name: &str) -> Option<u32> {
        self.versions(name).next_back()
    }

    /// The registered versions of `name`, ascending.
    pub fn versions(&self, name: &str) -> impl DoubleEndedIterator<Item = u32> + '_ {
        self.analyzers
            .get(name)
            .into_iter()
            .flat_map(|versions| versions.keys().copied())
    }
}
