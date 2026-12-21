//! `persia` says on standard error that the build's Unicode tables are not at the version analysis is defined by, and
//! says nothing of them otherwise (ROADMAP 10.5.13, ADR-0025 decision 4). Alone in its test target: `just repo-checks`
//! and CI's `repo-checks` job run it again in a probe build (`--cfg persia_unicode_report_probe`, ROADMAP 10.5.19) by
//! naming the target (`--test unicode_tables_warning`), which fails when the target is gone; a test-name filter that
//! matches nothing passes.

#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

use persia_engine::db::{Database, DatabaseOptions};

fn persia(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_persia"))
        .args(args)
        .output()
        .unwrap()
}

/// Only the standard library's tables can differ, and this test is compiled with the binary's toolchain and flags,
/// so `unicode_tables_warning` here is the binary's: with the pinned toolchain it is `None`, and in a probe build,
/// whose report reads the standard library as at a version no Rust carries, it is `Some`. The probe runs set
/// `PERSIA_EXPECT_UNICODE_REPORT`, which fails a build with nothing to report: without it, a build the flag did not
/// reach would pass as a second "nothing reported" run. `--version` prints its line alone either way.
#[test]
fn a_command_warns_of_unicode_tables_at_another_version_and_of_nothing_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.persia");
    drop(Database::create(&path, DatabaseOptions::default()).unwrap());
    let out = persia(&["verify", path.to_str().unwrap()]);
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    match persia_engine::analysis::unicode_tables_warning() {
        None => {
            assert!(
                std::env::var_os("PERSIA_EXPECT_UNICODE_REPORT").is_none(),
                "PERSIA_EXPECT_UNICODE_REPORT is set, and this build has nothing to report: the run that must show \
                 the warning needs `--cfg persia_unicode_report_probe` in RUSTFLAGS, or a toolchain whose std is at \
                 another Unicode version (ADR-0025 decision 4)"
            );
            assert!(!stderr.contains("Unicode tables"), "{stderr}");
        }
        Some(warning) => {
            // The other way round: a probe build outside the probe run (the flag leaked into RUSTFLAGS) would pass
            // here and never run the "nothing reported" side.
            assert!(
                !cfg!(persia_unicode_report_probe)
                    || std::env::var_os("PERSIA_EXPECT_UNICODE_REPORT").is_some(),
                "a probe build (`--cfg persia_unicode_report_probe`) outside the probe run, which sets \
                 PERSIA_EXPECT_UNICODE_REPORT: the flag reached a normal run"
            );
            assert_eq!(stderr, format!("persia: warning: {warning}\n"));
        }
    }
    let out = persia(&["--version"]);
    assert_eq!(out.stderr, b"");
}
