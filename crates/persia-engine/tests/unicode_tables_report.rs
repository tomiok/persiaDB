//! The `tracing` warning of a build whose Unicode tables are not at the version analysis is defined by (SPEC §6.3.1;
//! ROADMAP 10.5.13, ADR-0025 decision 4), for a process that creates its databases. Alone in its test binary: the
//! warning is logged once per process, and a scoped subscriber may miss a callsite that a test on another thread
//! registered first. `unicode_tables_report_open.rs` is the same for a process that only opens one.
//!
//! Invariant: a process that creates databases logs `persia_analysis::unicode_tables_warning()` as one warning when
//! it is `Some`, however many it creates, and no such warning when it is `None`.
//!
//! Which side runs depends on the toolchain, since only the standard library's tables can be at another version
//! (the two crates fail the build). With the pinned toolchain the tables agree and the test shows that a creation
//! warns of nothing. `just repo-checks` and CI's `repo-checks` job run this file again with the dated nightly, whose
//! standard library is ahead: there it shows the one warning. Those runs set `PERSIA_EXPECT_UNICODE_REPORT`, which
//! fails a build with nothing to report.

#![allow(clippy::unwrap_used, missing_docs)] // Tests: inputs are fixed.

use persia_engine::db::{Database, DatabaseOptions};
use persia_storage::container::sim::SimFile;

#[path = "support/table_warnings.rs"]
mod table_warnings;

#[test]
fn creations_warn_once_of_tables_at_another_unicode_version_and_of_nothing_otherwise() {
    table_warnings::assert_reported_once(|| {
        for id in [[1; 16], [2; 16]] {
            Database::create_on(SimFile::new(), id, DatabaseOptions::default()).unwrap();
        }
    });
}
