//! Ranking and relaxation settings of a collection (SPEC §6.2.3, §7.6).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Ranking settings (SPEC §6.2.3). The default has no static rank.
///
/// ```
/// use persia_engine::schema::{RankingConfig, StaticRank};
///
/// assert_eq!(RankingConfig::default().static_rank, None);
/// let by_sales = RankingConfig::default().static_rank(Some(StaticRank::new("sales")));
/// assert_eq!(by_sales.static_rank.map(|r| r.field), Some("sales".to_owned()));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct RankingConfig {
    /// A per-document score added to the text score, or none.
    pub static_rank: Option<StaticRank>,
}

// The setters of `#[non_exhaustive]` settings (ROADMAP 10.1.16, ADR-0063 amended): another crate starts from
// `default()` and sets what it needs.
impl RankingConfig {
    /// These settings with `static_rank`, or without one.
    ///
    /// ```
    /// use persia_engine::schema::{RankingConfig, StaticRank};
    ///
    /// let ranking = RankingConfig::default().static_rank(Some(StaticRank::new("sales")));
    /// assert!(ranking.static_rank.is_some());
    /// assert_eq!(ranking.static_rank(None), RankingConfig::default());
    /// ```
    #[must_use]
    pub fn static_rank(mut self, static_rank: Option<StaticRank>) -> Self {
        self.static_rank = static_rank;
        self
    }
}

/// `weight · function(value of field)`, added to every hit's score (SPEC §6.2.3, §7.2).
///
/// ```
/// use persia_engine::schema::{RankFn, StaticRank};
///
/// let rank = StaticRank::new("sales");
/// assert_eq!((rank.field.as_str(), rank.weight, rank.function), ("sales", 1.0, RankFn::Log1p));
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct StaticRank {
    /// An `i64`, `f64` or `datetime` field.
    pub field: String,
    /// `0 ≤ weight ≤ 1000`.
    pub weight: f64,
    /// How the field's value is shaped.
    pub function: RankFn,
}

impl StaticRank {
    /// A static rank on `field` with weight 1 and [`RankFn::Log1p`].
    ///
    /// ```
    /// use persia_engine::schema::{RankFn, StaticRank};
    ///
    /// let rank = StaticRank::new(String::from("views"));
    /// assert_eq!((rank.field.as_str(), rank.weight, rank.function), ("views", 1.0, RankFn::Log1p));
    /// ```
    pub fn new(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            weight: 1.0,
            function: RankFn::default(),
        }
    }

    /// This static rank with weight `weight`.
    ///
    /// ```
    /// use persia_engine::schema::{RankFn, RankingConfig, StaticRank};
    ///
    /// let rank = StaticRank::new("sales").weight(0.5).function(RankFn::Linear);
    /// assert_eq!((rank.field.as_str(), rank.weight, rank.function), ("sales", 0.5, RankFn::Linear));
    /// let ranking = RankingConfig::default().static_rank(Some(rank));
    /// assert!(ranking.static_rank.is_some());
    /// ```
    #[must_use]
    pub const fn weight(mut self, weight: f64) -> Self {
        self.weight = weight;
        self
    }

    /// This static rank with `function`.
    ///
    /// ```
    /// use persia_engine::schema::{RankFn, StaticRank};
    ///
    /// assert_eq!(StaticRank::new("sales").function(RankFn::Linear).function, RankFn::Linear);
    /// ```
    #[must_use]
    pub const fn function(mut self, function: RankFn) -> Self {
        self.function = function;
        self
    }
}

/// The function of a [`StaticRank`].
///
/// ```
/// use persia_engine::schema::RankFn;
///
/// assert_eq!(RankFn::default(), RankFn::Log1p);
/// assert_eq!(serde_json::to_string(&RankFn::Linear)?, r#""linear""#);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum RankFn {
    /// `ln(1 + max(value, 0))`: diminishing returns, the default (SPEC §6.2.3).
    #[default]
    Log1p,
    /// `max(value, 0)`.
    Linear,
}

impl RankFn {
    /// The function's name in a collection definition.
    ///
    /// ```
    /// use persia_engine::schema::RankFn;
    ///
    /// assert_eq!((RankFn::Log1p.name(), RankFn::Linear.name()), ("log1p", "linear"));
    /// ```
    pub const fn name(self) -> &'static str {
        match self {
            Self::Log1p => "log1p",
            Self::Linear => "linear",
        }
    }
}

/// Collection defaults of the relaxation cascade (SPEC §6.2.3, §7.6); a query's `relax` overrides them.
///
/// The defaults: enabled, `min_results` 1, every level, the `static_rank` fallback, no fill, filters never relaxed, a
/// budget of 50 ms. [`Self::MIN_RESULTS`] and [`Self::BUDGET_MS`] bound `min_results` and `budget_ms`.
///
/// ```
/// use persia_engine::schema::{Fallback, FilterRelaxation, Levels, RelaxationConfig};
///
/// let relax = RelaxationConfig::default();
/// assert_eq!((relax.enabled, relax.min_results, relax.fill, relax.budget_ms), (true, 1, false, 50));
/// assert_eq!((relax.levels, relax.fallback, relax.filters), (Levels::Default, Fallback::StaticRank, FilterRelaxation::Never));
/// assert!(RelaxationConfig::MIN_RESULTS.contains(&relax.min_results));
/// assert!(RelaxationConfig::BUDGET_MS.contains(&relax.budget_ms));
/// assert!(!RelaxationConfig::MIN_RESULTS.contains(&0));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RelaxationConfig {
    /// `false` runs L0 (`exact`) only.
    pub enabled: bool,
    /// Relax while there are fewer hits than this, `1..=10_000`.
    pub min_results: u32,
    /// The levels after L0, before the fallback.
    pub levels: Levels,
    /// What L5 does.
    pub fallback: Fallback,
    /// Keep relaxing to fill the page once `min_results` is reached.
    pub fill: bool,
    /// Whether filters may be relaxed.
    pub filters: FilterRelaxation,
    /// Work budget of the cascade in milliseconds, `1..=60_000`.
    pub budget_ms: u32,
}

impl RelaxationConfig {
    /// `min_results`' range (SPEC §6.2.3), for the collection's setting and a query's override alike.
    pub const MIN_RESULTS: core::ops::RangeInclusive<u32> = 1..=10_000;
    /// [`Self::MIN_RESULTS`] as an error names it.
    pub(crate) const MIN_RESULTS_ALLOWED: &'static str = "1..=10000";
    /// `budget_ms`' range (SPEC §6.2.3).
    pub const BUDGET_MS: core::ops::RangeInclusive<u32> = 1..=60_000;
    /// [`Self::BUDGET_MS`] as an error names it.
    pub(crate) const BUDGET_MS_ALLOWED: &'static str = "1..=60000";
}

impl Default for RelaxationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_results: 1,
            levels: Levels::Default,
            fallback: Fallback::StaticRank,
            fill: false,
            filters: FilterRelaxation::Never,
            budget_ms: 50,
        }
    }
}

impl RelaxationConfig {
    /// These settings with relaxation on, or off (`false` runs L0 only).
    ///
    /// ```
    /// use persia_engine::schema::{Fallback, FilterRelaxation, Level, Levels, RelaxationConfig};
    ///
    /// let relax = RelaxationConfig::default()
    ///     .min_results(5)
    ///     .levels(Levels::Custom(vec![Level::Prefix, Level::Fuzzy]))
    ///     .fallback(Fallback::None)
    ///     .fill(true)
    ///     .filters(FilterRelaxation::LastResort)
    ///     .budget_ms(20);
    /// assert_eq!((relax.min_results, relax.fill, relax.budget_ms), (5, true, 20));
    /// assert_eq!(relax.levels, Levels::Custom(vec![Level::Prefix, Level::Fuzzy]));
    /// assert_eq!((relax.fallback, relax.filters), (Fallback::None, FilterRelaxation::LastResort));
    /// assert!(!RelaxationConfig::default().enabled(false).enabled);
    /// ```
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// These settings relaxing while there are fewer hits than `min_results`.
    ///
    /// ```
    /// use persia_engine::schema::RelaxationConfig;
    ///
    /// assert_eq!(RelaxationConfig::default().min_results(5).min_results, 5);
    /// ```
    #[must_use]
    pub const fn min_results(mut self, min_results: u32) -> Self {
        self.min_results = min_results;
        self
    }

    /// These settings with `levels` after L0.
    ///
    /// ```
    /// use persia_engine::schema::{Level, Levels, RelaxationConfig};
    ///
    /// let relax = RelaxationConfig::default().levels(Levels::Custom(vec![Level::Fuzzy]));
    /// assert_eq!(relax.levels.resolve(), [Level::Fuzzy]);
    /// ```
    #[must_use]
    pub fn levels(mut self, levels: Levels) -> Self {
        self.levels = levels;
        self
    }

    /// These settings with `fallback` at L5.
    ///
    /// ```
    /// use persia_engine::schema::{Fallback, RelaxationConfig};
    ///
    /// assert_eq!(RelaxationConfig::default().fallback(Fallback::None).fallback, Fallback::None);
    /// ```
    #[must_use]
    pub const fn fallback(mut self, fallback: Fallback) -> Self {
        self.fallback = fallback;
        self
    }

    /// These settings filling the page past `min_results`, or not.
    ///
    /// ```
    /// use persia_engine::schema::RelaxationConfig;
    ///
    /// assert!(RelaxationConfig::default().fill(true).fill);
    /// ```
    #[must_use]
    pub const fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    /// These settings with `filters`: whether filters may be relaxed.
    ///
    /// ```
    /// use persia_engine::schema::{FilterRelaxation, RelaxationConfig};
    ///
    /// let relax = RelaxationConfig::default().filters(FilterRelaxation::LastResort);
    /// assert_eq!(relax.filters, FilterRelaxation::LastResort);
    /// ```
    #[must_use]
    pub const fn filters(mut self, filters: FilterRelaxation) -> Self {
        self.filters = filters;
        self
    }

    /// These settings with a work budget of `budget_ms` milliseconds.
    ///
    /// ```
    /// use persia_engine::schema::RelaxationConfig;
    ///
    /// assert_eq!(RelaxationConfig::default().budget_ms(20).budget_ms, 20);
    /// ```
    #[must_use]
    pub const fn budget_ms(mut self, budget_ms: u32) -> Self {
        self.budget_ms = budget_ms;
        self
    }
}
/// Which relaxation levels run after L0 (SPEC §7.6).
///
/// ```
/// use persia_engine::schema::{Level, Levels};
///
/// assert_eq!(Levels::default().resolve(), Level::ALL);
/// assert_eq!(Levels::Custom(vec![Level::Prefix, Level::Fuzzy]).resolve(), [Level::Prefix, Level::Fuzzy]);
/// assert!(Levels::Custom(Vec::new()).resolve().is_empty()); // L0 and the fallback only
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Levels {
    /// Every level, as this version of the engine defines them: a later version may add levels.
    #[default]
    Default,
    /// These levels only: distinct and in cascade order.
    Custom(Vec<Level>),
}

impl Levels {
    /// What breaks SPEC §6.2.3's rule for custom levels (distinct, in cascade order), if anything.
    pub(crate) fn problem(&self) -> Option<&'static str> {
        let Self::Custom(levels) = self else {
            return None;
        };
        levels.windows(2).find_map(|pair| match pair {
            [a, b] if a == b => Some("a level is listed twice"),
            [a, b] if a > b => {
                Some("levels must be in cascade order (synonyms, drop_terms, prefix, fuzzy)")
            }
            _ => None,
        })
    }

    /// The levels that run, in cascade order.
    pub fn resolve(&self) -> &[Level] {
        match self {
            Self::Default => &Level::ALL,
            Self::Custom(levels) => levels,
        }
    }
}

/// A relaxation level between L0 (`exact`) and L5 (`fallback`); ordered as the cascade runs them.
///
/// ```
/// use persia_engine::schema::Level;
///
/// assert!(Level::Synonyms < Level::DropTerms && Level::DropTerms < Level::Prefix && Level::Prefix < Level::Fuzzy);
/// assert_eq!(Level::ALL.len(), 4);
/// assert_eq!(serde_json::from_str::<Level>(r#""drop_terms""#)?, Level::DropTerms);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Level {
    /// L1: expand terms with the collection's synonyms.
    Synonyms,
    /// L2: require fewer of the query's terms.
    DropTerms,
    /// L3: prefix-expand terms.
    Prefix,
    /// L4: edit-distance matching.
    Fuzzy,
}

impl Level {
    /// Every level, in cascade order.
    pub const ALL: [Self; 4] = [Self::Synonyms, Self::DropTerms, Self::Prefix, Self::Fuzzy];

    /// The level's name in a collection definition and in responses.
    ///
    /// ```
    /// use persia_engine::schema::Level;
    ///
    /// assert_eq!(Level::DropTerms.name(), "drop_terms");
    /// assert_eq!(Level::Fuzzy.to_string(), "fuzzy");
    /// ```
    pub const fn name(self) -> &'static str {
        match self {
            Self::Synonyms => "synonyms",
            Self::DropTerms => "drop_terms",
            Self::Prefix => "prefix",
            Self::Fuzzy => "fuzzy",
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What the last relaxation level (L5) returns (SPEC §7.6).
///
/// ```
/// use persia_engine::schema::Fallback;
///
/// assert_eq!(Fallback::default(), Fallback::StaticRank);
/// assert_eq!(serde_json::from_str::<Fallback>(r#""none""#)?, Fallback::None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Fallback {
    /// The top documents by static rank, or the most recently indexed without one.
    #[default]
    StaticRank,
    /// Nothing: the query may return no hits.
    None,
}

impl Fallback {
    /// The fallback's name in a collection definition.
    ///
    /// ```
    /// use persia_engine::schema::Fallback;
    ///
    /// assert_eq!((Fallback::StaticRank.name(), Fallback::None.name()), ("static_rank", "none"));
    /// ```
    pub const fn name(self) -> &'static str {
        match self {
            Self::StaticRank => "static_rank",
            Self::None => "none",
        }
    }
}

/// Whether the cascade may relax filters (SPEC §7.6).
///
/// ```
/// use persia_engine::schema::FilterRelaxation;
///
/// assert_eq!(FilterRelaxation::default(), FilterRelaxation::Never);
/// assert_eq!(serde_json::from_str::<FilterRelaxation>(r#""last_resort""#)?, FilterRelaxation::LastResort);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FilterRelaxation {
    /// Filters always hold.
    #[default]
    Never,
    /// Filters may be dropped by one last step, after every other level, only when those found fewer than
    /// `min_results` hits (SPEC §7.6, ROADMAP 8.2.6, ADR-0047).
    LastResort,
}

impl FilterRelaxation {
    /// The setting's name in a collection definition.
    ///
    /// ```
    /// use persia_engine::schema::FilterRelaxation;
    ///
    /// assert_eq!((FilterRelaxation::Never.name(), FilterRelaxation::LastResort.name()), ("never", "last_resort"));
    /// ```
    pub const fn name(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::LastResort => "last_resort",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let r = RelaxationConfig::default();
        assert!(r.enabled);
        assert_eq!(r.min_results, 1);
        assert_eq!(r.levels, Levels::Default);
        assert_eq!(r.fallback, Fallback::StaticRank);
        assert!(!r.fill);
        assert_eq!(r.filters, FilterRelaxation::Never);
        assert_eq!(r.budget_ms, 50);
        assert_eq!(RankingConfig::default().static_rank, None);
        let s = StaticRank::new("sales");
        assert_eq!((s.weight, s.function), (1.0, RankFn::Log1p));
    }

    #[test]
    fn default_levels_are_the_whole_cascade_in_order() {
        let all = Levels::Default.resolve();
        assert_eq!(all, Level::ALL);
        assert!(all.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(Levels::Custom(vec![Level::Fuzzy]).resolve(), [Level::Fuzzy]);
    }
}
