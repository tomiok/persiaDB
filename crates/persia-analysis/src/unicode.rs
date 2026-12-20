//! The Unicode version of the tables a build analyzes with (SPEC §6.3.1; ADR-0025 decision 4, ADR-0075).
//!
//! Analyzer output is defined by three sets of tables: the UAX #29 word boundaries of `unicode-segmentation`, the
//! normalization tables of `unicode-normalization`, and the `char` properties and case mappings of the standard
//! library. The tests of this repository compare all three with [`UNICODE_VERSION`], and they never run in the build
//! of a program that depends on this crate. So such a build is told in two ways:
//!
//! - **The two crates stop the build.** The manifest keeps both on the releases that carry [`UNICODE_VERSION`], so
//!   only a `[patch]` or a release that breaks that rule can move them, and a constant then fails to evaluate with a
//!   message that names the crate.
//! - **The standard library is reported.** Its tables come with the compiler, which a user chooses and a release
//!   cannot pin, so a build on a Rust whose standard library is at another Unicode version compiles.
//!   [`UNICODE_TABLES`] states what it has, and [`unicode_tables_warning`] is the sentence `persia-engine` logs once
//!   at an open and the `persia` command prints.

/// The Unicode version whose tables define tokenization and token filters (SPEC §6.3.1, §6.3.2): the UAX #29 word
/// boundaries of `unicode-segmentation`, the normalization tables of `unicode-normalization` and the `char`
/// properties and case mappings of the standard library must all be at this version, so a dependency or toolchain
/// update cannot silently change what an analyzer version produces. In this repository a test fails when one of them
/// moves; in a build that depends on this crate the two crates fail to compile and the standard library is reported
/// ([`UNICODE_TABLES`], [`unicode_tables_warning`]). After moving it, the fingerprint test
/// (`tests/unicode_fingerprints.rs`) lists the built-in analyzers whose output it changed in the probe contexts, and
/// each gets a new version, added by hand to [`BUILTIN_ANALYZERS`](crate::BUILTIN_ANALYZERS) (SPEC §6.3.1, ADR-0025).
pub const UNICODE_VERSION: (u8, u8, u8) = (18, 0, 0);

/// The Unicode version of each set of tables this build analyzes with, by where the tables come from:
/// `unicode-segmentation`, `unicode-normalization` and `std`, in that order.
///
/// The first two are always [`UNICODE_VERSION`]: the crate does not compile otherwise. The third is the standard
/// library's of the Rust this build was compiled with, and may be another version: text can then analyze differently
/// from SPEC §6.3.1 wherever the two versions differ in a case mapping or a `char` property
/// ([`unicode_tables_warning`] says so in a sentence).
///
/// ```
/// use persia_analysis::{UNICODE_TABLES, UNICODE_VERSION};
///
/// let [(segmentation, s), (normalization, n), (std, _)] = UNICODE_TABLES;
/// assert_eq!((segmentation, s), ("unicode-segmentation", UNICODE_VERSION));
/// assert_eq!((normalization, n), ("unicode-normalization", UNICODE_VERSION));
/// assert_eq!(std, "std");
/// ```
pub const UNICODE_TABLES: [(&str, (u8, u8, u8)); 3] = [
    (
        "unicode-segmentation",
        narrow(unicode_segmentation::UNICODE_VERSION),
    ),
    (
        "unicode-normalization",
        unicode_normalization::UNICODE_VERSION,
    ),
    ("std", char::UNICODE_VERSION),
];

/// `unicode-segmentation` states its version in `u64`s. A field past `u8::MAX` saturates: it is then no Unicode
/// version this crate could be at, and still compares unequal.
const fn narrow(version: (u64, u64, u64)) -> (u8, u8, u8) {
    const fn field(n: u64) -> u8 {
        if n > u8::MAX as u64 {
            u8::MAX
        } else {
            #[allow(clippy::cast_possible_truncation)] // at most u8::MAX, checked above
            let narrowed = n as u8;
            narrowed
        }
    }
    (field(version.0), field(version.1), field(version.2))
}

/// Whether `found` is [`UNICODE_VERSION`], field by field: tuples do not compare in a constant.
const fn at_pinned(found: (u8, u8, u8)) -> bool {
    found.0 == UNICODE_VERSION.0 && found.1 == UNICODE_VERSION.1 && found.2 == UNICODE_VERSION.2
}

/// How both messages start. A literal, as a constant cannot format: a unit test holds it to [`UNICODE_VERSION`].
macro_rules! pinned {
    () => {
        "persia-analysis analyzes text by Unicode 18.0.0 (persia_analysis::UNICODE_VERSION, SPEC 6.3.1), and "
    };
}

/// The requirements are literals too: `cargo test -p xtask` holds them to the workspace's manifest.
const SEGMENTATION: &str = concat!(
    pinned!(),
    "the `unicode-segmentation` of this build carries the word-boundary tables of another Unicode version. This \
     crate requires `~1.14.0`, the releases that carry them: look for a `[patch]` that replaces the crate."
);

const NORMALIZATION: &str = concat!(
    pinned!(),
    "the `unicode-normalization` of this build carries the normalization tables of another Unicode version. This \
     crate requires `=0.1.26`, the release that carries them: look for a `[patch]` that replaces the crate."
);

// The check of the two crates: a constant, so `cargo check` evaluates it too, in every build that compiles this
// crate. The standard library is not checked here: a release cannot choose a user's compiler, so its tables are
// reported instead (`unicode_tables_warning`), and the tests below hold them to the version in this repository.
const _: () = {
    let [(_, segmentation), (_, normalization), _] = UNICODE_TABLES;
    assert!(at_pinned(segmentation), "{}", SEGMENTATION);
    assert!(at_pinned(normalization), "{}", NORMALIZATION);
};

/// What a build whose tables are not all at [`UNICODE_VERSION`] tells its user, or `None` when they are: the
/// sentence `persia-engine` logs once per process at an open (a `tracing` warning) and the `persia` command prints
/// to standard error.
///
/// Only the standard library can be at another version ([`UNICODE_TABLES`]): its tables come with the Rust a
/// program is compiled with. With the toolchain this repository pins there is nothing to report:
///
/// ```
/// # if char::UNICODE_VERSION == persia_analysis::UNICODE_VERSION {
/// assert_eq!(persia_analysis::unicode_tables_warning(), None);
/// # }
/// ```
pub fn unicode_tables_warning() -> Option<String> {
    warning_for(&reported_tables())
}

/// The tables the report reads: [`UNICODE_TABLES`].
#[cfg(not(persia_unicode_report_probe))]
const fn reported_tables() -> [(&'static str, (u8, u8, u8)); 3] {
    UNICODE_TABLES
}

/// A probe build (`--cfg persia_unicode_report_probe`, the warning-side runs of `just repo-checks`; ROADMAP 10.5.19,
/// ADR-0025 decision 5): the report reads the standard library as at a Unicode version no Rust carries, so an open
/// and the `persia` command show the warning on a toolchain whose tables agree, as every toolchain's do once the
/// analyzers are on the newest Unicode version. Analysis and [`UNICODE_TABLES`] are untouched: the switch can add a
/// warning, never hide one. A cfg and not a feature, so no dependent and no `--all-features` can turn it on.
#[cfg(persia_unicode_report_probe)]
const fn reported_tables() -> [(&'static str, (u8, u8, u8)); 3] {
    let [segmentation, normalization, (std, _)] = UNICODE_TABLES;
    [segmentation, normalization, (std, PROBE_STD)]
}

/// What a probe build reports the standard library as: the stand-in `cargo xtask unicode-tables` writes into its
/// copies of the two crates.
#[cfg(persia_unicode_report_probe)]
const PROBE_STD: (u8, u8, u8) = (99, 0, 0);

/// [`unicode_tables_warning`] of `tables`, each a source and the Unicode version of its tables.
fn warning_for(tables: &[(&str, (u8, u8, u8))]) -> Option<String> {
    let moved: Vec<String> = tables
        .iter()
        .filter(|(_, version)| *version != UNICODE_VERSION)
        .map(|(source, version)| format!("{source} is on {}", dotted(*version)))
        .collect();
    if moved.is_empty() {
        return None;
    }
    Some(format!(
        "this build analyzes text with Unicode tables of another version than {pinned}, the version analysis is \
         defined by (SPEC 6.3.1): {moved}. Text can analyze differently from a build on {pinned} wherever the \
         versions differ, so index and query with the same build. Rust {msrv} carries {pinned} \
         (docs/stability.md, \"Supported Rust versions\")",
        pinned = dotted(UNICODE_VERSION),
        moved = moved.join(", "),
        msrv = env!("CARGO_PKG_RUST_VERSION"),
    ))
}

/// `major.minor.update`.
fn dotted((major, minor, update): (u8, u8, u8)) -> String {
    format!("{major}.{minor}.{update}")
}

#[cfg(test)]
mod tests {
    use super::{
        NORMALIZATION, SEGMENTATION, UNICODE_TABLES, UNICODE_VERSION, at_pinned, dotted, narrow,
        unicode_tables_warning, warning_for,
    };

    #[test]
    fn only_the_pinned_version_passes() {
        let (major, minor, update) = UNICODE_VERSION;
        assert!(at_pinned(UNICODE_VERSION));
        assert!(!at_pinned((major + 1, minor, update)));
        assert!(!at_pinned((major - 1, minor, update)));
        assert!(!at_pinned((major, minor + 1, update)));
        assert!(!at_pinned((major, minor, update + 1)));
    }

    #[test]
    fn narrowing_keeps_versions_and_saturates_past_u8() {
        assert_eq!(narrow((18, 0, 0)), (18, 0, 0));
        assert_eq!(narrow((255, 1, 2)), (255, 1, 2));
        assert_eq!(narrow((256, u64::MAX, 0)), (255, 255, 0));
        // 274 is 18 modulo 256: a truncating cast would read it as the pinned major.
        assert!(!at_pinned(narrow((274, 0, 0))));
    }

    /// The tables are read from where they come from, in the order the check and the report assume.
    #[test]
    fn the_tables_are_the_three_sources_in_order() {
        let (major, minor, update) = unicode_segmentation::UNICODE_VERSION;
        let segmentation = (
            u8::try_from(major).unwrap(),
            u8::try_from(minor).unwrap(),
            u8::try_from(update).unwrap(),
        );
        assert_eq!(
            UNICODE_TABLES,
            [
                ("unicode-segmentation", segmentation),
                (
                    "unicode-normalization",
                    unicode_normalization::UNICODE_VERSION
                ),
                ("std", char::UNICODE_VERSION),
            ]
        );
    }

    /// The messages are literals (a constant cannot format): they must follow `UNICODE_VERSION` when it moves, and
    /// each names its own crate.
    #[test]
    fn the_build_errors_name_the_pinned_version_and_their_crate() {
        let version = format!("Unicode {} ", dotted(UNICODE_VERSION));
        for (message, own, other) in [
            (
                SEGMENTATION,
                "`unicode-segmentation`",
                "`unicode-normalization`",
            ),
            (
                NORMALIZATION,
                "`unicode-normalization`",
                "`unicode-segmentation`",
            ),
        ] {
            assert!(message.contains(&version), "{message}");
            assert!(message.contains(own), "{message}");
            assert!(!message.contains(other), "{message}");
        }
    }

    /// Fails on a `unicode-segmentation`, `unicode-normalization` or toolchain update that moves to another Unicode
    /// version: bump `UNICODE_VERSION` deliberately, together with the versions of the analyzers it changes, which
    /// `tests/unicode_fingerprints.rs` lists (SPEC §6.3.1, ADR-0025). For the two crates the constant above fails
    /// first; for the standard library this is the check, on the pinned toolchain and on the MSRV (ADR-0075).
    #[test]
    fn unicode_tables_are_at_the_pinned_version() {
        const BUMP: &str = "Unicode tables moved: bump UNICODE_VERSION, then run `cargo test -p persia-analysis \
                            --release --features slow --test unicode_fingerprints` and give every analyzer it lists \
                            a new version (ADR-0025)";
        for (source, version) in UNICODE_TABLES {
            assert_eq!(version, UNICODE_VERSION, "{source} tables. {BUMP}");
        }
        // A probe build reports the standard library as at another version, whatever it is at.
        #[cfg(not(persia_unicode_report_probe))]
        assert_eq!(unicode_tables_warning(), None);
        #[cfg(persia_unicode_report_probe)]
        assert!(
            unicode_tables_warning().is_some_and(|w| w.contains("std is on 99.0.0")),
            "a probe build reports the standard library"
        );
    }

    #[test]
    fn tables_at_the_pinned_version_warn_of_nothing() {
        assert_eq!(warning_for(&[]), None);
        assert_eq!(
            warning_for(&[("std", UNICODE_VERSION), ("other", UNICODE_VERSION)]),
            None
        );
    }

    #[test]
    fn the_warning_names_each_source_that_moved_and_both_versions() {
        let (major, minor, update) = UNICODE_VERSION;
        let pinned = dotted(UNICODE_VERSION);
        let newer = (major + 1, minor, update);
        let warning = warning_for(&[
            ("unicode-segmentation", UNICODE_VERSION),
            ("unicode-normalization", UNICODE_VERSION),
            ("std", newer),
        ])
        .unwrap();
        assert!(
            warning.contains(&format!("std is on {}", dotted(newer))),
            "{warning}"
        );
        assert!(
            warning.contains(&format!("another version than {pinned},")),
            "{warning}"
        );
        assert!(!warning.contains("unicode-segmentation"), "{warning}");
        assert!(
            warning.contains(&format!(
                "Rust {} carries {pinned}",
                env!("CARGO_PKG_RUST_VERSION")
            )),
            "{warning}"
        );
        // Every source that moved, in the order given: an older version and an update version count too.
        let warning = warning_for(&[
            ("a", (major - 1, minor, update)),
            ("b", UNICODE_VERSION),
            ("c", (major, minor, update + 1)),
        ])
        .unwrap();
        assert!(
            warning.contains(&format!(
                ": a is on {}, c is on {}. ",
                dotted((major - 1, minor, update)),
                dotted((major, minor, update + 1))
            )),
            "{warning}"
        );
    }
}
