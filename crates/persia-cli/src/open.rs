//! How `persia stats` and `persia dump documents` open a database (ROADMAP 10.4.1): read-only and without the writer
//! lock (SPEC §8.4), so a live writer may have it open, and with the built-in analyzers only. Also the error of an
//! open through the embedded API, by `persia search` and `persia import` ([`facade_opening`]).
//!
//! A schema may name an analyzer registered by the application (SPEC §6.2.2), which this command cannot load. The open
//! skips the analysis of those `text` fields while it replays the WAL, as `persia verify` does (ROADMAP 6.6.8): the
//! documents are read whole, and neither command searches.

use std::path::Path;

use anyhow::{Context, Result, bail};
use persia_engine::db::{DatabaseOptions, ReadOnlyDatabase};

/// Opens the database in the container file at `path` read-only. It writes nothing and creates nothing: a path that
/// is not a file fails before any open.
pub fn read_only(path: &Path) -> Result<ReadOnlyDatabase> {
    if !path.is_file() {
        bail!("{} is not a container file", path.display());
    }
    let options = DatabaseOptions::default();
    ReadOnlyDatabase::open_skipping_analysis(path, &options.registry)
        .with_context(|| format!("opening {}", path.display()))
}

/// The error of a failed open of `path` through the embedded API (`persia search`, `persia import`): `err` with
/// `opening <path>` in front, unless its message already starts with that, as the open errors of `persia::Db` do, so
/// the path is not said twice (ROADMAP 10.5.52). One that does not name the path (a thread that did not start) gets
/// it. The message is not a stable interface: if its wording changes, the path is said twice again, which
/// `tests/unsupported_analyzer.rs` catches.
pub fn facade_opening(path: &Path, err: persia::Error) -> anyhow::Error {
    let context = format!("opening {}", path.display());
    let named = err
        .message()
        .strip_prefix(&context)
        .is_some_and(|rest| rest.starts_with(": "));
    if named {
        anyhow::Error::new(err)
    } else {
        anyhow::Error::new(err).context(context)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use super::*;

    /// The open errors of `persia::Db` name the path, so it is not said again; one that does not gets it.
    #[test]
    fn the_path_is_named_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.persia");
        std::fs::write(&path, "not a database").unwrap();
        let named = persia::Db::open(&path).unwrap_err();
        let message = named.message().to_owned();
        assert!(
            message.starts_with(&format!("opening {}: ", path.display())),
            "{message}"
        );
        assert_eq!(
            format!("{:#}", facade_opening(&path, named))
                .matches("opening ")
                .count(),
            1
        );

        let unnamed = persia::Db::open("s3://bucket/app").unwrap_err();
        let message = unnamed.message().to_owned();
        let shown = format!(
            "{:#}",
            facade_opening(Path::new("s3://bucket/app"), unnamed)
        );
        assert_eq!(shown, format!("opening s3://bucket/app: {message}"));
    }
}
