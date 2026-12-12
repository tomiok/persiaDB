//! The report of Unicode tables at another version than analysis is defined by (SPEC §6.3.1; ROADMAP 10.5.13,
//! ADR-0025 decision 4).
//!
//! The two crates that carry tables cannot be at another version: `persia-analysis` does not compile then. The
//! standard library's can, since they come with the Rust a program is compiled with, so an open says it: one `tracing`
//! warning per process, the first time a database is opened or created.

use std::sync::Once;

static REPORTED: Once = Once::new();

/// Warns, once per process, when this build's tables are not all at `persia_analysis::UNICODE_VERSION`. Every open
/// calls it: `recovery::load`, the open sequence every handle runs (the writer, a read-only handle, and the
/// compact-only and mark-only opens), and the creation of a database.
pub(super) fn report_once() {
    REPORTED.call_once(|| {
        if let Some(warning) = persia_analysis::unicode_tables_warning() {
            tracing::warn!("{warning}");
        }
    });
}
