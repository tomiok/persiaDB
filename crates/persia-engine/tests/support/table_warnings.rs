//! The `tracing` warnings a closure logs, and what they must say of the build's Unicode tables (ROADMAP 10.5.13):
//! shared by `unicode_tables_report.rs` and `unicode_tables_report_open.rs`, each alone in its test binary.

use std::sync::{Arc, Mutex};

/// A subscriber that keeps the message of each warning.
#[derive(Default)]
struct Warnings(Mutex<Vec<String>>);

struct Message<'a>(&'a mut String);

impl tracing::field::Visit for Message<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            *self.0 = format!("{value:?}");
        }
    }
}

impl tracing::Subscriber for Warnings {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::WARN {
            let mut message = String::new();
            event.record(&mut Message(&mut message));
            self.0.lock().unwrap().push(message);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// Runs `opens` and checks what it logged about the tables: `persia_analysis::unicode_tables_warning()` as exactly
/// one warning when it is `Some`, and nothing when it is `None`. A run that sets `PERSIA_EXPECT_UNICODE_REPORT` (the
/// probe-build runs of `just repo-checks` and CI, `--cfg persia_unicode_report_probe`) must be on the `Some` side:
/// without that, a build the flag did not reach would pass as a second "nothing reported" run. Prints which side ran
/// (shown under `-- --nocapture`).
pub fn assert_reported_once(opens: impl FnOnce()) {
    let expected = persia_analysis::unicode_tables_warning();
    let warnings = Arc::new(Warnings::default());
    tracing::subscriber::with_default(Arc::clone(&warnings), opens);
    let warnings = warnings.0.lock().unwrap();
    let about_tables: Vec<&String> = warnings
        .iter()
        .filter(|w| w.contains("Unicode tables"))
        .collect();
    match expected {
        None => {
            assert!(
                std::env::var_os("PERSIA_EXPECT_UNICODE_REPORT").is_none(),
                "PERSIA_EXPECT_UNICODE_REPORT is set, and this build has nothing to report: the run that must show \
                 the warning needs `--cfg persia_unicode_report_probe` in RUSTFLAGS, or a toolchain whose std is at \
                 another Unicode version (ADR-0025 decision 4)"
            );
            println!("the tables of this build are at the pinned version: no warning expected");
            assert!(about_tables.is_empty(), "{about_tables:?}");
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
            println!("the tables of this build moved: one warning expected: {warning}");
            assert_eq!(about_tables, [&warning], "{warnings:?}");
        }
    }
}
