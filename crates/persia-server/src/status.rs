//! How a failure becomes a gRPC status (SPEC §12.2 "Errors"; ROADMAP 13.0.8).
//!
//! The server maps the embedded [`ErrorCode`] and nothing else: it never looks at an error's sources, which are
//! the engine's types. Every status of an embedded code carries the code's name under `persia-error-code`, the
//! stable part a client branches on, since several codes share one gRPC code. The service's own refusals carry the name
//! of the embedded code that fits ([`not_serving`], [`ahead`], [`invalid`], [`limit`]); a status tonic makes itself
//! has no embedded code, and no key. A status of the `Put` stream also carries `persia-put-count`, the documents the
//! stream put before it failed: [`with_put_count`].

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use persia::ErrorCode;
use tonic::metadata::MetadataValue;
use tonic::{Code, Status};

use crate::request_id::RequestId;

/// The metadata key of the embedded code's name (`PERSIA_NOT_FOUND`, ...).
pub(crate) const ERROR_CODE_KEY: &str = "persia-error-code";

/// The metadata key of a `Put` status's count (SPEC §12.2): in decimal, the documents of the messages the stream put
/// before the failing one.
pub(crate) const PUT_COUNT_KEY: &str = "persia-put-count";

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
        // `Denied` is the node's credentials at its object store, never the caller's.
        ErrorCode::Io | ErrorCode::Denied | ErrorCode::Busy | ErrorCode::Panic => Code::Internal,
        ErrorCode::Transient | ErrorCode::Closed | ErrorCode::Poisoned => Code::Unavailable,
        ErrorCode::Limit => Code::ResourceExhausted,
        ErrorCode::Cancelled => Code::DeadlineExceeded,
        // The server's own (SPEC §12.3): the embedded API never returns it.
        ErrorCode::Unauthenticated => Code::Unauthenticated,
        // `ErrorCode` is `#[non_exhaustive]`: a code added later answers `UNKNOWN` until it has a row here, and a
        // test over `ErrorCode::ALL` fails until then.
        _ => Code::Unknown,
    }
}

/// Whether a request causes this code, so its message is the embedded one: the same text the embedded API gives.
/// Any other code is the server's state or fault, and its embedded message may name the server's files: it is
/// logged, and the status says only the code and the request id.
///
/// The decision is by code alone. `persia` keeps its storage out of two of these codes: no storage `NotFound` or
/// `InvalidInput` is `NotFound` or `InvalidArgument` (ADR-0063, amended for ROADMAP 13.0.22). Other failures of
/// the lower layers can still get one of them (`AlreadyExists`, `Unsupported`, `Limit`, `ReadOnly`; that
/// amendment's item 5).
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

/// The status of a call a node does not serve in its phase: it is `starting`, or `stopping` (a write once the stop
/// began, any call once the database is taken to be closed). The embedded code that fits is `Closed`.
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

/// The status of a request that the service itself refuses as invalid, which no embedded call would see (a `Put`
/// message with no documents, an absent `BlobRef`, a blob id that is not 64 lowercase hex digits, more `user_meta`
/// entries than a blob may have, a repeated `user_meta` key): `INVALID_ARGUMENT` as `InvalidArgument`, a code a
/// request causes, so `text` is the whole message, as an embedded message is.
pub(crate) fn invalid(text: &str) -> Status {
    let code = ErrorCode::InvalidArgument;
    made(grpc_code(code), code, text)
}

/// The status of a request that is over a limit of the service's own, which no embedded call would see (SPEC §12.2:
/// a request message over the request limit, a `Put` message of too many documents, blob data over the blob cap, a
/// `Get` or `Search` response over the response limit): `RESOURCE_EXHAUSTED` as `Limit`, a code a request causes,
/// so `text` is the whole message, as an embedded message is. The request id travels beside it, as with every
/// status the service makes.
pub(crate) fn limit(text: &str) -> Status {
    let code = ErrorCode::Limit;
    made(grpc_code(code), code, text)
}

/// The status of a call over `--max-concurrent-requests` (SPEC §12.2 "Load limits"): `UNAVAILABLE` as `Transient`,
/// the one code worth retrying blindly. The call was not started, and nothing of it was read.
pub(crate) fn overloaded(max: usize, id: &RequestId) -> Status {
    let code = ErrorCode::Transient;
    let text = format!(
        "the server is at its limit of concurrent calls, {max} (--max-concurrent-requests)"
    );
    server_side(grpc_code(code), code, &text, id)
}

/// The status of a call on a connection of the health checks' reserve (SPEC §12.2 "Load limits"; ROADMAP
/// 13.0.44): `UNAVAILABLE` as `Transient`, as a call over the limit on calls. The server holds `--max-connections`,
/// so the call was not started, and nothing of it was read: a client connects again, with backoff.
pub(crate) fn reserved(id: &RequestId) -> Status {
    let code = ErrorCode::Transient;
    let text = "the server is at its limit of connections (--max-connections), and this connection serves the \
                health checks only";
    server_side(grpc_code(code), code, text, id)
}

/// The status of a call without the API key or the client certificate the server asks for (SPEC §12.3; ROADMAP
/// 13.0.11): `UNAUTHENTICATED` as `Unauthenticated`. One text for every cause, which the log has at `debug`: a
/// status does not tell a peer with no key what it lacks. Nothing of the call was read.
pub(crate) fn unauthenticated(id: &RequestId) -> Status {
    let code = ErrorCode::Unauthenticated;
    let text = "the call does not carry the credentials this server asks for";
    server_side(grpc_code(code), code, text, id)
}

/// The status of a call whose wait passed `--request-timeout` (SPEC §12.2 "Load limits"): `DEADLINE_EXCEEDED` as
/// `Cancelled`, a code a request causes, so the text is the whole message. `waiting_for` is what the call waited
/// for; nothing of that wait was submitted.
pub(crate) fn waited_too_long(waiting_for: &str, timeout: Duration) -> Status {
    let code = ErrorCode::Cancelled;
    let seconds = timeout.as_secs();
    made(
        grpc_code(code),
        code,
        &format!("waited more than {seconds} s for {waiting_for} (--request-timeout)"),
    )
}

/// `status` with the count of a `Put` stream under [`PUT_COUNT_KEY`] (SPEC §12.2): the documents of the messages
/// put before the failing one, `0` included. It is added to any status, the service's or one tonic made for the
/// stream, and changes nothing else of it: the code, the message, the other metadata and the source stay. A count
/// set twice holds the later value.
pub(crate) fn with_put_count(mut status: Status, documents: u64) -> Status {
    // Decimal digits: always a metadata value.
    status
        .metadata_mut()
        .insert(PUT_COUNT_KEY, MetadataValue::from(documents));
    status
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
            (ErrorCode::Unauthenticated, Code::Unauthenticated),
            (ErrorCode::Denied, Code::Internal),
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

    /// SPEC §12.3: one status for every cause, `UNAUTHENTICATED` as `PERSIA_UNAUTHENTICATED`, with the request id
    /// and nothing of what the call carried.
    #[test]
    fn a_call_without_its_credentials_answers_unauthenticated() {
        let status = unauthenticated(&id());
        assert_eq!(status.code(), Code::Unauthenticated);
        assert_eq!(key(&status), Some("PERSIA_UNAUTHENTICATED"));
        assert_eq!(
            status.message(),
            "PERSIA_UNAUTHENTICATED: the call does not carry the credentials this server asks for (request id \
             req-7)"
        );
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
    }

    const WITHHELD: &str = "the server could not complete the call; its log has the details";

    /// A real `Io` of the embedded API (ROADMAP 13.0.22): the code `persia` gives a failure of its storage that
    /// is not the caller's. The open of a directory is one a test can make. The status says the code and the
    /// request id, nothing of the path, and the cause is one `ERROR` line under that id.
    ///
    /// It passes without the leaf's classification change (this open was `Io` before it): it is the server half of
    /// the leaf's [T], the status and the log line for that code. `persia`'s own tests hold the classification.
    ///
    /// The code of this open was run on Linux only; on macOS and Windows it is read from the code. The directory
    /// opened is one inside the temporary directory, because a read-write open on Windows makes its lock file
    /// beside the path it opens: that file is then removed with the temporary directory.
    #[test]
    fn an_io_failure_is_the_servers_and_is_logged() {
        crate::test_log::capture();
        let dir = tempfile::tempdir().unwrap();
        let opened = dir.path().join("a-directory");
        std::fs::create_dir(&opened).unwrap();
        let failure = persia::Db::open(&opened).unwrap_err();
        assert_eq!(failure.code(), ErrorCode::Io, "{failure}");
        let cause = failure.to_string();
        let path = opened.display().to_string();
        assert!(cause.contains(&path), "{cause}");

        let status = from_error(failure, &id_named("log-test-io"));
        assert_eq!(status.code(), Code::Internal);
        assert_eq!(key(&status), Some("PERSIA_IO"));
        assert_eq!(
            status.message(),
            format!("PERSIA_IO: {WITHHELD} (request id log-test-io)")
        );
        assert!(!status.message().contains(&path));
        let lines = crate::test_log::lines("log-test-io");
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(lines[0].contains("ERROR"), "{lines:#?}");
        assert!(lines[0].contains("code=\"PERSIA_IO\""), "{lines:#?}");
        assert!(
            lines[0].contains(&cause),
            "the whole embedded message: {lines:#?}"
        );
    }

    /// A read that finds stored bytes gone, the local form of ROADMAP 13.0.22's case (no local file has a missing
    /// segment object): a file closed, opened again read-write and cut under the open database. The read is the
    /// server's failure, its status names neither the file nor the place, and the cause is logged.
    ///
    /// It passes without the leaf's classification change (a cut file was `Corrupt` before it): it is the server
    /// half of the leaf's [T], the status and the log line for that code.
    ///
    /// The file is opened again because the process that wrote a file still reads what it wrote, and with no block
    /// cache so that the read goes to the file. Unix only: whether Windows lets a file be cut under a database that
    /// holds it open is not known.
    #[cfg(unix)]
    #[test]
    fn a_read_of_missing_bytes_is_the_servers_and_its_cause_is_logged() {
        const DOCUMENTS: u32 = 2000;
        const CUT: u64 = 16384;

        crate::test_log::capture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let db = persia::Db::open(&path).unwrap();
        let notes = db
            .create_collection_json(
                r#"{"name": "notes", "fields": {"body": {"type": "text", "stored": true}}}"#,
            )
            .unwrap();
        let schema = notes.schema().unwrap();
        // Bodies that differ, drawn from 256 words: the file is several times the cut whatever the compression
        // makes of them, and its index stays small (a word of its own for each place would be a term each).
        let mut drawn = 0x9e37_79b9_u32;
        let docs: Vec<persia::Document> = (0..DOCUMENTS)
            .map(|n| {
                let body: Vec<String> = (0..12)
                    .map(|_| {
                        drawn = drawn.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        format!("w{:02x}", drawn >> 24)
                    })
                    .collect();
                let json = format!(r#"{{"id": "n{n:04}", "body": "{}"}}"#, body.join(" "));
                persia::Document::from_json(&json, &schema).unwrap()
            })
            .collect();
        // One batch: one sync, where a put for each document would sync 2000 times.
        notes.put_batch(&docs).unwrap();
        db.close().unwrap();
        // Under 1 MiB, so no compaction is ever due (SPEC §4.6) and nothing replaces the file while it is cut.
        let len = std::fs::metadata(&path).unwrap().len();
        assert!((4 * CUT..1 << 20).contains(&len), "{len} bytes");

        let db = persia::OpenOptions::new()
            .block_cache_bytes(0)
            .open(&path)
            .unwrap();
        let notes = db.collection("notes").unwrap();
        // The last document put: the cut leaves the first bytes of the file.
        let last = format!("n{:04}", DOCUMENTS - 1);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(CUT)
            .unwrap();
        let failure = notes.get_json(&last).unwrap_err();
        assert_eq!(failure.code(), ErrorCode::Corrupt, "{failure}");
        let cause = failure.to_string();

        let status = from_error(failure, &id_named("log-test-cut"));
        assert_eq!(status.code(), Code::DataLoss);
        assert_eq!(key(&status), Some("PERSIA_CORRUPT"));
        assert_eq!(
            status.message(),
            format!("PERSIA_CORRUPT: {WITHHELD} (request id log-test-cut)")
        );
        let directory = dir.path().display().to_string();
        assert!(!status.message().contains(&directory));
        assert!(!status.message().contains("offset"));
        let lines = crate::test_log::lines("log-test-cut");
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(lines[0].contains("ERROR"), "{lines:#?}");
        assert!(lines[0].contains("code=\"PERSIA_CORRUPT\""), "{lines:#?}");
        assert!(
            lines[0].contains(&cause),
            "the whole embedded message: {lines:#?}"
        );
        let closed = db.close().unwrap_err();
        assert_eq!(closed.code(), ErrorCode::Corrupt, "{closed}");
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
    }

    /// The count of a `Put` status (SPEC §12.2; ROADMAP 13.0.5): the key holds the number in decimal, and the
    /// status is otherwise the one it was, whether the service made it or tonic did.
    #[test]
    fn a_count_is_added_to_any_status_and_changes_nothing_else() {
        fn count(status: &Status) -> Vec<&str> {
            let values = status.metadata().get_all(PUT_COUNT_KEY);
            values.iter().map(|value| value.to_str().unwrap()).collect()
        }

        // A status of the service: a real embedded error, with its code's name, its message and its source.
        let dir = tempfile::tempdir().unwrap();
        let db = persia::Db::open(dir.path().join("app.persia")).unwrap();
        let missing = db.collection("absent").unwrap_err();
        let message = missing.message().to_owned();
        let plain = from_error(missing, &id());
        assert_eq!(
            count(&plain),
            Vec::<&str>::new(),
            "no count before one is added"
        );
        let counted = with_put_count(plain, 0);
        assert_eq!(count(&counted), ["0"], "zero is a count");
        assert_eq!(counted.code(), Code::NotFound);
        assert_eq!(counted.message(), message);
        assert_eq!(key(&counted), Some("PERSIA_NOT_FOUND"));
        assert!(std::error::Error::source(&counted).is_some());
        db.close().unwrap();

        // The server's own refusal, and the largest count.
        let counted = with_put_count(not_serving("stopping", &id()), u64::MAX);
        assert_eq!(count(&counted), ["18446744073709551615"]);
        assert_eq!(counted.code(), Code::Unavailable);
        assert_eq!(
            counted.message(),
            "PERSIA_CLOSED: the server is stopping (request id req-7)"
        );
        assert_eq!(key(&counted), Some("PERSIA_CLOSED"));

        // A status tonic made for the stream: it has no embedded code, and gets none. A message over the request
        // limit passes here in the same way, with tonic's code and text: the request-id service rewrites it on
        // its way out (`request_id::rewrite_oversize`), and keeps this count.
        let text = "Error, decoded message length too large: found 17825793 bytes, the limit is: 17825792 bytes";
        let mut tonics = Status::out_of_range(text);
        tonics
            .metadata_mut()
            .insert("x-other", "kept".parse().unwrap());
        let counted = with_put_count(tonics, 12);
        assert_eq!(count(&counted), ["12"]);
        assert_eq!(counted.code(), Code::OutOfRange);
        assert_eq!(counted.message(), text);
        assert_eq!(key(&counted), None);
        let other = counted.metadata().get("x-other").unwrap();
        assert_eq!(other.to_str().unwrap(), "kept");
        assert_eq!(counted.metadata().len(), 2, "{counted:?}");

        // What a client reads of it (SPEC §12.2 "Message sizes"; ROADMAP 13.0.12): on its way out the request-id
        // service makes it the service's own refusal, and keeps the count and the other metadata.
        let mut leaving = counted.clone().into_http::<()>();
        crate::request_id::rewrite_oversize(&mut leaving, crate::limits::Limits::DEFAULT);
        let read = Status::from_header_map(leaving.headers()).unwrap();
        assert_eq!(read.code(), Code::ResourceExhausted);
        assert_eq!(key(&read), Some("PERSIA_LIMIT"));
        assert_eq!(count(&read), ["12"]);
        assert!(!read.message().contains("17825793"), "{read:?}");
        let other = read.metadata().get("x-other").unwrap();
        assert_eq!(other.to_str().unwrap(), "kept");

        // Set twice, the key holds one value: the later one.
        let twice = with_put_count(with_put_count(counted, 3), 7);
        assert_eq!(count(&twice), ["7"]);
        assert_eq!(twice.metadata().len(), 2, "{twice:?}");
    }

    /// A refusal of the service's own, for a request no embedded call sees: the embedded code that fits, and the
    /// text as the whole message, as an embedded message is.
    #[test]
    fn a_request_the_service_refuses_itself_is_an_invalid_argument() {
        let status = invalid("a Put message holds no document");
        assert_eq!(status.code(), Code::InvalidArgument);
        assert_eq!(key(&status), Some("PERSIA_INVALID_ARGUMENT"));
        assert_eq!(status.message(), "a Put message holds no document");
    }

    /// A limit of the service's own (the blob cap, SPEC §12.2): the embedded code a client already branches on for a
    /// limit, and the text as the whole message. A long text is cut as any message is.
    #[test]
    fn a_request_over_a_limit_of_the_services_own_is_a_limit() {
        let text = "blob data of 16777217 bytes: one message carries at most 16777216";
        let status = limit(text);
        assert_eq!(status.code(), Code::ResourceExhausted);
        assert_eq!(key(&status), Some("PERSIA_LIMIT"));
        assert_eq!(status.message(), text);

        let long = limit(&"x".repeat(5000));
        assert_eq!(long.message().len(), MAX_MESSAGE);
        assert!(long.message().ends_with(CUT));
        assert_eq!(key(&long), Some("PERSIA_LIMIT"));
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
