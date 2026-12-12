//! The `tracing` warning of a build whose Unicode tables are not at the version analysis is defined by (SPEC §6.3.1;
//! ROADMAP 10.5.13, ADR-0025 decision 4), for a process that only opens databases: the golden database of
//! `tests/fixtures/database/v1.0/`, which this process does not write. Alone in its test binary, for the reasons
//! `unicode_tables_report.rs` gives; that file is the same for a process that creates its databases.
//!
//! Invariant: a process that opens databases, as a writer or read-only, logs
//! `persia_analysis::unicode_tables_warning()` as one warning when it is `Some`, however many it opens, and no such
//! warning when it is `None`.

#![allow(clippy::unwrap_used, missing_docs)] // Tests: inputs are fixed.

use std::path::PathBuf;

use persia_analysis::AnalyzerRegistry;
use persia_engine::db::{Database, DatabaseOptions, ReadOnlyDatabase};
use persia_storage::container::sim::SimFile;

#[path = "support/table_warnings.rs"]
mod table_warnings;

#[test]
fn opens_warn_once_of_tables_at_another_unicode_version_and_of_nothing_otherwise() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/database/v1.0/blob-ref.persia");
    let stored = std::fs::read(path).unwrap();
    table_warnings::assert_reported_once(|| {
        ReadOnlyDatabase::open_on(
            SimFile::from_bytes(stored.clone()),
            &AnalyzerRegistry::builtin(),
        )
        .unwrap();
        Database::open_on(
            SimFile::from_bytes(stored.clone()),
            DatabaseOptions::default(),
        )
        .unwrap();
        ReadOnlyDatabase::open_on(SimFile::from_bytes(stored), &AnalyzerRegistry::builtin())
            .unwrap();
    });
}
