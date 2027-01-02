//! Each cause once (ROADMAP 10.5.58): every variant that holds a cause returns it from `source()` and leaves it out of
//! its own text, so a printer that joins the chain of causes (anyhow's `{:#}`) prints it once; and an [`Error`] over
//! it builds its message from that whole chain, so its message still holds the cause.
//!
//! The rows are the variants of ROADMAP 10.5.58 that this crate can build. Two are checked in `persia-storage`, which
//! can build them, and only by reading here (the message comes from the same chain): `container::Error::
//! CompactedNotDurable` (its `Relocation` has private fields) and the private `ThenFailed` of `then_failed`, which
//! `persia-storage` keeps inside an `io::Error`.

use std::error::Error as StdError;

use persia_engine::memtable::Logged;
use persia_engine::merge::MergeError;
use persia_engine::search::request::{CursorTokenError, QueryRequestError, ResponseJsonError};

use super::*;

/// `error`, then each of its causes, joined by `: `: what anyhow's `{:#}` prints, written here so the test does not
/// lean on the code under test.
pub(super) fn joined(error: &(dyn StdError + 'static)) -> String {
    let mut text = error.to_string();
    let mut next = error.source();
    while let Some(cause) = next {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        next = cause.source();
    }
    text
}

/// One variant: its own text, its cause's text (the error `source()` returns), the chain joined, and the message of
/// the [`Error`] the embedded API makes of it.
struct Row {
    name: &'static str,
    own: String,
    cause: String,
    joined: String,
    message: String,
}

/// The row of the variant `make` builds, whose [`Error`] is `facade` of a second one (the errors are not `Clone`).
fn row<E: StdError + 'static>(
    name: &'static str,
    make: impl Fn() -> E,
    facade: impl FnOnce(E) -> Error,
) -> Row {
    let variant = make();
    let cause = variant
        .source()
        .unwrap_or_else(|| panic!("{name}: no source"))
        .to_string();
    Row {
        name,
        own: variant.to_string(),
        cause,
        joined: joined(&variant),
        message: facade(make()).message().to_owned(),
    }
}

fn os(text: &str) -> io::Error {
    io::Error::other(text.to_owned())
}

fn container_io(text: &str) -> ContainerError {
    ContainerError::Io {
        op: "sync",
        source: os(text),
    }
}

fn with_source(error: impl StdError + Send + Sync + 'static) -> Error {
    Error::with_source(Io, "doing it", error)
}

fn rows() -> Vec<Row> {
    let format_corrupt = || {
        format_error!(corrupt, corrupt);
        corrupt
    };
    let block = || ReadError::Block {
        kind: SectionKind::TermDict,
        field: 3,
        source: format_corrupt(),
    };
    let document = || ReadError::Document {
        docid: 4,
        source: blob_ref_error(0),
    };
    let wal_log = || WalWriteError::Log(container_io("the WAL's disk is gone"));
    vec![
        row(
            "DatabaseError::Container",
            || DatabaseError::Container(container_io("disk gone")),
            Error::wrap,
        ),
        row(
            "DatabaseError::OpenSegment",
            || DatabaseError::OpenSegment {
                collection: "c".into(),
                id: segment_id(),
                source: block(),
            },
            Error::wrap,
        ),
        row(
            "DatabaseError::ReadSegment",
            || DatabaseError::ReadSegment {
                collection: "c".into(),
                id: segment_id(),
                source: document(),
            },
            Error::wrap,
        ),
        row(
            "DatabaseError::Sidecar",
            || DatabaseError::Sidecar {
                collection: "c".into(),
                id: segment_id(),
                source: SidecarError::Corrupt {
                    what: "a set out of order",
                },
            },
            Error::wrap,
        ),
        row(
            "DatabaseError::BatchRejected",
            || DatabaseError::BatchRejected {
                index: 2,
                source: MemtableError::Poisoned,
            },
            Error::wrap,
        ),
        row(
            "DatabaseError::Evolution",
            || DatabaseError::Evolution {
                collection: "c".into(),
                source: EvolutionError::FieldRemoved {
                    field: "gone".into(),
                },
            },
            Error::wrap,
        ),
        row(
            "DatabaseError::MergeThread",
            || DatabaseError::MergeThread(os("no threads left")),
            Error::wrap,
        ),
        row(
            "DatabaseError::CommitUnknown",
            || DatabaseError::CommitUnknown {
                seq: 3,
                source: Box::new(DatabaseError::Fenced {
                    object: "manifests/00000000000000000004.mf".into(),
                }),
            },
            Error::wrap,
        ),
        row(
            "DatabaseError::WriteUnknown",
            || DatabaseError::WriteUnknown {
                object: "wal/00000000000000000003.wal".into(),
                source: Box::new(DatabaseError::Fenced {
                    object: "wal/00000000000000000003.wal".into(),
                }),
            },
            Error::wrap,
        ),
        row(
            "DatabaseError::LogObject",
            || DatabaseError::LogObject {
                object: "wal/00000000000000000003.wal".into(),
                source: LogObjectError::Corrupt { what: "its length" },
            },
            Error::wrap,
        ),
        row(
            "lease::LeaseError::Thread",
            || LeaseError::Thread(os("no threads left")),
            |e| Error::wrap(DatabaseError::Lease(e)),
        ),
        row(
            "DatabaseError::ThenFailed",
            || DatabaseError::ThenFailed {
                error: Box::new(DatabaseError::NoSuchCollection {
                    name: "missing".into(),
                }),
                step: "syncing the WAL",
                later: Box::new(DatabaseError::Wal(wal_log())),
            },
            Error::wrap,
        ),
        row(
            "wal::ReplayError::Container",
            || ReplayError::Container(container_io("the log's disk is gone")),
            Error::wrap,
        ),
        row("wal::WalWriteError::Log", wal_log, |e| {
            Error::wrap(DatabaseError::Wal(e))
        }),
        row(
            "memtable::Logged::Log",
            || Logged::<io::Error>::Log(os("the log refused it")),
            with_source,
        ),
        row(
            "manifest::ApplyError::Evolution",
            || ApplyError::Evolution {
                collection: "c".into(),
                source: EvolutionError::FieldRemoved {
                    field: "gone".into(),
                },
            },
            Error::wrap,
        ),
        row("segment::ReadError::Block", block, Error::wrap),
        row("segment::ReadError::Document", document, Error::wrap),
        row(
            "merge::MergeError::Read",
            || MergeError::Read {
                segment: 7,
                source: block(),
            },
            with_source,
        ),
        row(
            "merge::MergeError::Verify",
            || MergeError::Verify { source: document() },
            with_source,
        ),
        row(
            "search::QueryRequestError::Cursor",
            || QueryRequestError::Cursor(CursorTokenError::Encoding),
            Error::wrap,
        ),
        row(
            "search::ResponseJsonError::Document",
            || ResponseJsonError::Document {
                id: "d1".into(),
                source: DocumentError::Json("not an object".into()),
            },
            with_source,
        ),
        row(
            "persia_storage::Error::Corrupt",
            || StorageError::Corrupt {
                key: key(),
                source: format_corrupt(),
            },
            |e| Error::wrap(DatabaseError::Storage(e)),
        ),
        row(
            "persia_storage::Error::Io",
            || StorageError::Io {
                op: Op::Put,
                target: "k".into(),
                source: os("disk full"),
            },
            |e| Error::wrap(DatabaseError::Storage(e)),
        ),
        row(
            "persia_storage::Error::Transient",
            || StorageError::Transient {
                op: Op::Get,
                target: "k".into(),
                source: "503 slow down".into(),
            },
            |e| Error::wrap(DatabaseError::Storage(e)),
        ),
        row(
            "persia_storage::container::Error::Io",
            || container_io("the container's disk is gone"),
            |e| Error::wrap(DatabaseError::Container(e)),
        ),
        row(
            "persia_storage::container::Error::CorruptTail",
            || ContainerError::CorruptTail {
                offset: 12_288,
                source: format_corrupt(),
                acknowledged: Some(16_384),
            },
            |e| Error::wrap(DatabaseError::Container(e)),
        ),
    ]
}

#[test]
fn each_variant_leaves_its_cause_to_source_and_the_message_holds_it() {
    let rows = rows();
    assert_eq!(
        rows.len(),
        27,
        "the variants of ROADMAP 10.5.58 but one, and the four of a remote writer"
    );
    for Row {
        name,
        own,
        cause,
        joined,
        message,
    } in rows
    {
        assert!(
            !own.contains(&cause),
            "{name}: its text holds its cause: {own}"
        );
        assert_eq!(joined.matches(&cause).count(), 1, "{name}: {joined}");
        assert!(message.ends_with(&joined), "{name}: {message}");
        assert_eq!(message.matches(&cause).count(), 1, "{name}: {message}");
    }
}

/// `ThenFailed`'s text names the step and the later failure with its causes (`later` is not a source), and the
/// first failure only as its source.
#[test]
fn then_failed_shows_the_later_failure_with_its_causes() {
    let error = DatabaseError::ThenFailed {
        error: Box::new(DatabaseError::NoSuchCollection {
            name: "missing".into(),
        }),
        step: "syncing the WAL",
        later: Box::new(DatabaseError::Wal(WalWriteError::Log(container_io(
            "the WAL's disk is gone",
        )))),
    };
    assert_eq!(
        error.to_string(),
        "syncing the WAL then failed (WAL write failed: I/O error in container sync: the WAL's disk is gone), \
         after the first error"
    );
    assert_eq!(
        joined(&error),
        format!("{error}: no collection \"missing\"")
    );
}
