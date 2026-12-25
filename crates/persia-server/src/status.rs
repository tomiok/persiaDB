//! How a failure becomes a gRPC status (SPEC §12.2 "Errors"; ROADMAP 13.0.8).
//!
//! The server maps the embedded [`ErrorCode`] and nothing else: it never looks at an error's sources, which are
//! the engine's types. Every status of an embedded code carries the code's name under `persia-error-code`, the
//! stable part a client branches on, since several codes share one gRPC code; a call that is not served yet has no
//! embedded code, and no key.

use std::borrow::Cow;
use std::sync::Arc;

use persia::ErrorCode;
use tonic::{Code, Status};

use crate::request_id::RequestId;

/// The metadata key of the embedded code's name (`PERSIA_NOT_FOUND`, ...).
pub(crate) const ERROR_CODE_KEY: &str = "persia-error-code";

/// The most bytes of a status message. A message travels in a header, percent-encoded (at most three bytes for
/// one), and a client may refuse a header list above 16 KiB, which would lose the status with it.
const MAX_MESSAGE: usize = 1024;

/// What ends a message that was cut.
const CUT: &str = "…";

/// The gRPC code of an embedded code: the table of SPEC §12.2.
pub(crate) const fn grpc_code(code: ErrorCode) -> Code {
    match code {
        ErrorCode::NotFound => Code::NotFound,
        ErrorCode::AlreadyExists => Code::AlreadyExists,
        ErrorCode::Conflict => Code::Aborted,
        ErrorCode::InvalidArgument => Code::InvalidArgument,
        ErrorCode::Corrupt => Code::DataLoss,
        ErrorCode::Unsupported | ErrorCode::ReadOnly => Code::FailedPrecondition,
        // `Busy` and `Panic` are never returned from Rust (they are the C ABI's).
        ErrorCode::Io | ErrorCode::Busy | ErrorCode::Panic => Code::Internal,
        ErrorCode::Transient | ErrorCode::Closed | ErrorCode::Poisoned => Code::Unavailable,
        ErrorCode::Limit => Code::ResourceExhausted,
        ErrorCode::Cancelled => Code::DeadlineExceeded,
        // `ErrorCode` is `#[non_exhaustive]`: a code added later answers `UNKNOWN` until it has a row here, and a
        // test over `ErrorCode::ALL` fails until then.
        _ => Code::Unknown,
    }
}

/// Whether a request causes this code, so its message is the embedded one: the same text the embedded API gives.
/// Any other code is the server's state or fault, and its embedded message may name the server's files: it is
/// logged, and the status says only the code and the request id.
///
/// The decision is by code alone. For the calls served it holds that such a message is about the caller's own
/// input; a lower layer's failure can reach these codes too (a missing storage object is `NotFound`), which
/// ROADMAP 13.0.22 settles before a call that reads segments or blobs is served.
const fn caused_by_request(code: Code) -> bool {
    matches!(
        code,
        Code::NotFound
            | Code::AlreadyExists
            | Code::InvalidArgument
            | Code::ResourceExhausted
            | Code::FailedPrecondition
            | Code::DeadlineExceeded
    )
}

/// The status of a failed embedded call.
pub(crate) fn from_error(err: persia::Error, id: &RequestId) -> Status {
    let mut status = of_code(err.code(), err.message(), id);
    if !caused_by_request(status.code()) {
        tracing::error!(request_id = %id, code = err.code().as_str(), "{err}");
    }
    // For the server's own logs: a source is never sent.
    status.set_source(Arc::new(err));
    status
}

/// The status of an embedded `code` whose message is `message`: the table's gRPC code, the message policy, and
/// the code's name under [`ERROR_CODE_KEY`].
fn of_code(code: ErrorCode, message: &str, id: &RequestId) -> Status {
    let grpc = grpc_code(code);
    if caused_by_request(grpc) {
        made(grpc, code, message)
    } else {
        server_side(
            grpc,
            code,
            "the server could not complete the call; its log has the details",
            id,
        )
    }
}

/// A status about the server's state or fault: the code's name, a fixed text, and the request id to find it by.
fn server_side(grpc: Code, code: ErrorCode, text: &str, id: &RequestId) -> Status {
    made(
        grpc,
        code,
        &format!("{}: {text} (request id {id})", code.as_str()),
    )
}

/// A status with its message cut to [`MAX_MESSAGE`] and the code's name in its metadata.
fn made(grpc: Code, code: ErrorCode, message: &str) -> Status {
    let mut status = Status::new(grpc, cut(message));
    // A code's name is ASCII, so it always parses; the key is left out sooner than the call panics.
    if let Ok(name) = code.as_str().parse() {
        status.metadata_mut().insert(ERROR_CODE_KEY, name);
    }
    status
}

/// `message`, or its longest prefix that ends at a character boundary and, with `…`, fits [`MAX_MESSAGE`] bytes.
fn cut(message: &str) -> Cow<'_, str> {
    if message.len() <= MAX_MESSAGE {
        return Cow::Borrowed(message);
    }
    let room = MAX_MESSAGE - CUT.len();
    let end = message
        .char_indices()
        .map(|(at, character)| at + character.len_utf8())
        .take_while(|&end| end <= room)
        .last()
        .unwrap_or(0);
    // `end` is the end of a character, so the prefix exists.
    Cow::Owned(format!("{}{CUT}", message.get(..end).unwrap_or_default()))
}

/// The status of a call that reached a node whose database is not open: it is `starting` or `stopping`. The
/// embedded code that fits is `Closed`.
pub(crate) fn not_serving(doing: &str, id: &RequestId) -> Status {
    let code = ErrorCode::Closed;
    server_side(grpc_code(code), code, &format!("the server is {doing}"), id)
}

/// The status of a read whose `min_seq` is above `committed`, the newest commit of this read-write node: `ABORTED`
/// as `Conflict` (SPEC §12.2 "Errors"). A writer publishes every commit it makes, so a larger seq is not one of this
/// database's: the file was replaced or restored, the seq is another database's, or a power loss undid the commit
/// (§8.6). No wait would ever serve it. What a reader behind `min_seq` answers is ROADMAP 13.2.
pub(crate) fn ahead(min_seq: u64, committed: u64, id: &RequestId) -> Status {
    let code = ErrorCode::Conflict;
    let text = format!("min_seq {min_seq} is above the newest commit of this node, {committed}");
    server_side(grpc_code(code), code, &text, id)
}

/// The status of a fault of the server's own that no embedded error states; `detail` goes to the log, never to the
/// client. `INTERNAL` as `Io`, the embedded code of a failure that is not the caller's.
pub(crate) fn fault(detail: &dyn std::fmt::Display, id: &RequestId) -> Status {
    let code = ErrorCode::Io;
    tracing::error!(request_id = %id, code = code.as_str(), "{detail}");
    of_code(code, "", id)
}

/// The status of a call of `persia.proto` that the server does not serve yet; `leaf` is the ROADMAP leaf that
/// wires it. It carries no `persia-error-code`: no embedded code means "not served".
pub(crate) fn unserved(call: &str, leaf: &str) -> Status {
    Status::unimplemented(format!("{call} is not served yet (ROADMAP {leaf})"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: inputs are fixed.

    use super::*;

    fn id() -> RequestId {
        let mut headers = tonic::codegen::http::HeaderMap::new();
        headers.insert(crate::request_id::KEY, "req-7".parse().unwrap());
        RequestId::from_headers(&headers)
    }

    fn key(status: &Status) -> Option<&str> {
        status
            .metadata()
            .get(ERROR_CODE_KEY)
            .map(|value| value.to_str().unwrap())
    }

    /// The table of SPEC §12.2, row by row: a change here is a change of the wire contract (`docs/stability.md`).
    #[test]
    fn the_table_is_the_specs() {
        let table = [
            (ErrorCode::NotFound, Code::NotFound),
            (ErrorCode::AlreadyExists, Code::AlreadyExists),
            (ErrorCode::Conflict, Code::Aborted),
            (ErrorCode::InvalidArgument, Code::InvalidArgument),
            (ErrorCode::Corrupt, Code::DataLoss),
            (ErrorCode::Unsupported, Code::FailedPrecondition),
            (ErrorCode::Io, Code::Internal),
            (ErrorCode::Transient, Code::Unavailable),
            (ErrorCode::Busy, Code::Internal),
            (ErrorCode::Panic, Code::Internal),
            (ErrorCode::Closed, Code::Unavailable),
            (ErrorCode::Limit, Code::ResourceExhausted),
            (ErrorCode::ReadOnly, Code::FailedPrecondition),
            (ErrorCode::Poisoned, Code::Unavailable),
            (ErrorCode::Cancelled, Code::DeadlineExceeded),
        ];
        let rows: Vec<ErrorCode> = table.iter().map(|row| row.0).collect();
        assert_eq!(rows, ErrorCode::ALL, "one row for each code, in its order");
        for (code, grpc) in table {
            assert_eq!(grpc_code(code), grpc, "{code:?}");
        }
    }

    /// `ErrorCode` is `#[non_exhaustive]`, so the match has a wildcard: a code added to `ALL` must get a row.
    #[test]
    fn every_code_has_a_row() {
        for &code in ErrorCode::ALL {
            assert_ne!(grpc_code(code), Code::Unknown, "{code:?} has no row");
            assert_ne!(grpc_code(code), Code::Ok, "{code:?}");
        }
    }

    #[test]
    fn every_status_names_its_code_and_follows_the_message_policy() {
        let id = id();
        for &code in ErrorCode::ALL {
            let status = of_code(
                code,
                "opening /srv/data/app.persia: no such collection \"x\"",
                &id,
            );
            assert_eq!(status.code(), grpc_code(code), "{code:?}");
            assert_eq!(key(&status), Some(code.as_str()), "{code:?}");
            let shown = matches!(
                code,
                ErrorCode::NotFound
                    | ErrorCode::AlreadyExists
                    | ErrorCode::InvalidArgument
                    | ErrorCode::Unsupported
                    | ErrorCode::Limit
                    | ErrorCode::ReadOnly
                    | ErrorCode::Cancelled
            );
            if shown {
                assert_eq!(
                    status.message(),
                    "opening /srv/data/app.persia: no such collection \"x\"",
                    "{code:?}: the embedded message"
                );
            } else {
                assert_eq!(
                    status.message(),
                    format!(
                        "{}: the server could not complete the call; its log has the details (request id req-7)",
                        code.as_str()
                    ),
                    "{code:?}: nothing of the embedded message"
                );
            }
        }
    }

    #[test]
    fn a_node_that_is_not_serving_answers_unavailable_as_closed() {
        for doing in ["starting", "stopping"] {
            let status = not_serving(doing, &id());
            assert_eq!(status.code(), Code::Unavailable);
            assert_eq!(key(&status), Some("PERSIA_CLOSED"));
            assert_eq!(
                status.message(),
                format!("PERSIA_CLOSED: the server is {doing} (request id req-7)")
            );
        }
    }

    /// Real errors of the embedded API, through `from_error`: a request-caused one keeps its message; the
    /// server's own state or fault says nothing of it, here not the path of the server's file.
    #[test]
    fn an_embedded_error_keeps_its_message_only_when_the_request_caused_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let db = persia::Db::open(&path).unwrap();
        let notes = db
            .create_collection_json(r#"{"name": "notes", "fields": {}}"#)
            .unwrap();

        let missing = db.collection("absent").unwrap_err();
        let message = missing.message().to_owned();
        let status = from_error(missing, &id());
        assert_eq!(status.code(), Code::NotFound);
        assert_eq!(key(&status), Some("PERSIA_NOT_FOUND"));
        assert_eq!(status.message(), message);
        assert!(message.contains("absent"), "{message}");

        db.close().unwrap();
        let closed = notes.get("a").unwrap_err();
        let status = from_error(closed, &id());
        assert_eq!(status.code(), Code::Unavailable);
        assert_eq!(key(&status), Some("PERSIA_CLOSED"));

        std::fs::write(&path, b"not a Persia database").unwrap();
        let corrupt = persia::Db::open(&path).unwrap_err();
        assert!(corrupt.message().contains("app.persia"), "{corrupt}");
        let status = from_error(corrupt, &id());
        assert_eq!(status.code(), Code::DataLoss);
        assert_eq!(key(&status), Some("PERSIA_CORRUPT"));
        assert_eq!(
            status.message(),
            "PERSIA_CORRUPT: the server could not complete the call; its log has the details (request id req-7)"
        );
        // The error stays with the status for the server's own use; a source is never sent.
        let source = std::error::Error::source(&status).unwrap();
        assert!(source.to_string().contains("app.persia"), "{source}");
    }

    fn id_named(text: &str) -> RequestId {
        let mut headers = tonic::codegen::http::HeaderMap::new();
        headers.insert(crate::request_id::KEY, text.parse().unwrap());
        RequestId::from_headers(&headers)
    }

    /// The other half of the message policy (SPEC §12.2): what a status withholds is in the server's log, under
    /// the request id the status names. A failure the request caused is not logged as an error.
    #[test]
    fn what_a_status_withholds_is_logged_under_its_request_id() {
        crate::test_log::capture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        std::fs::write(&path, b"not a Persia database").unwrap();
        let corrupt = persia::Db::open(&path).unwrap_err();
        let cause = corrupt.to_string();
        let status = from_error(corrupt, &id_named("log-test-corrupt"));
        assert!(status.message().ends_with("(request id log-test-corrupt)"));
        let lines = crate::test_log::lines("log-test-corrupt");
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(lines[0].contains("ERROR"), "{lines:#?}");
        assert!(lines[0].contains("code=\"PERSIA_CORRUPT\""), "{lines:#?}");
        assert!(
            lines[0].contains(&cause),
            "the whole embedded message: {lines:#?}"
        );
        assert!(cause.contains("app.persia"), "{cause}");

        let dir = tempfile::tempdir().unwrap();
        let db = persia::Db::open(dir.path().join("app.persia")).unwrap();
        let missing = db.collection("absent").unwrap_err();
        let status = from_error(missing, &id_named("log-test-missing"));
        assert_eq!(status.code(), Code::NotFound);
        assert_eq!(
            crate::test_log::lines("log-test-missing"),
            Vec::<String>::new()
        );
        db.close().unwrap();

        let status = fault(&"the-detail-of-the-fault", &id_named("log-test-fault"));
        assert!(!status.message().contains("the-detail-of-the-fault"));
        let lines = crate::test_log::lines("log-test-fault");
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(lines[0].contains("ERROR"), "{lines:#?}");
        assert!(lines[0].contains("code=\"PERSIA_IO\""), "{lines:#?}");
        assert!(lines[0].contains("the-detail-of-the-fault"), "{lines:#?}");
    }

    #[test]
    fn the_servers_own_refusals_carry_the_embedded_code_that_fits() {
        let ahead = ahead(9, 7, &id());
        assert_eq!(ahead.code(), Code::Aborted);
        assert_eq!(key(&ahead), Some("PERSIA_CONFLICT"));
        assert_eq!(
            ahead.message(),
            "PERSIA_CONFLICT: min_seq 9 is above the newest commit of this node, 7 (request id req-7)"
        );

        // The detail is for the log: nothing of it is in the status.
        let fault = fault(
            &"the schema of /srv/data/app.persia did not serialize",
            &id(),
        );
        assert_eq!(fault.code(), Code::Internal);
        assert_eq!(key(&fault), Some("PERSIA_IO"));
        assert_eq!(
            fault.message(),
            "PERSIA_IO: the server could not complete the call; its log has the details (request id req-7)"
        );
    }

    #[test]
    fn a_call_not_served_yet_has_no_embedded_code() {
        let status = unserved("Search", "13.0.6");
        assert_eq!(status.code(), Code::Unimplemented);
        assert_eq!(key(&status), None);
    }

    /// Every alignment of every character width against the limit: the cut is at most 1024 bytes, a prefix of the
    /// message that ends at a character boundary, and marked.
    #[test]
    fn a_long_message_is_cut_at_a_character_boundary() {
        // The contract's own numbers (SPEC §12.2), not only the constants: 1024 bytes, marked with an ellipsis.
        assert_eq!((MAX_MESSAGE, CUT), (1024, "\u{2026}"));
        assert_eq!(cut(&"a".repeat(1024)), "a".repeat(1024));
        assert_eq!(
            cut(&"a".repeat(1025)),
            format!("{}\u{2026}", "a".repeat(1021))
        );
        // Two-byte characters: 510 of them and the mark are 1023 bytes, and one more would be 1025.
        assert_eq!(
            cut(&"é".repeat(513)),
            format!("{}\u{2026}", "é".repeat(510))
        );
        for filler in ["a", "é", "€", "𝄞"] {
            for lead in 0..4 {
                for chars in 0..=1100 {
                    let message = format!("{}{}", "x".repeat(lead), filler.repeat(chars));
                    let shown = cut(&message);
                    if message.len() <= MAX_MESSAGE {
                        assert_eq!(shown, message, "a message that fits is not touched");
                        continue;
                    }
                    assert!(shown.len() <= MAX_MESSAGE, "{} bytes", shown.len());
                    let kept = shown.strip_suffix(CUT).unwrap();
                    assert!(message.starts_with(kept));
                    assert!(message.is_char_boundary(kept.len()));
                    // The longest such prefix: one more character would not fit.
                    let next = message.strip_prefix(kept).unwrap().chars().next().unwrap();
                    assert!(kept.len() + next.len_utf8() + CUT.len() > MAX_MESSAGE);
                }
            }
        }
        // A status of a request-caused code with a long message: the limit holds for the status too.
        let long = format!("invalid collection name {:?}", "n".repeat(5000));
        let status = of_code(ErrorCode::InvalidArgument, &long, &id());
        assert_eq!(status.message().len(), MAX_MESSAGE);
        assert!(status.message().ends_with(CUT));
        assert!(long.starts_with(status.message().strip_suffix(CUT).unwrap()));
    }
}
