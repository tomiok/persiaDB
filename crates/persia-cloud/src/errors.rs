//! `object_store`'s errors as the kinds of SPEC §10.1 (the table of SPEC §10.1.2).

use std::error::Error as StdError;
use std::io;

use object_store::RetryError;
use object_store::client::{HttpError, HttpErrorKind};
use persia_storage::{Error, Key, Op};

use crate::driver::Stopped;

/// `err`, from operation `op` on `target` (a key, or the prefix of a listing), as a storage error. `key` is the key
/// a `NotFound` names (`None` for a listing, where a missing object is not an error).
pub(crate) fn map(err: object_store::Error, op: Op, target: &str, key: Option<&Key>) -> Error {
    match err {
        object_store::Error::NotFound { .. } => match key {
            Some(key) => Error::NotFound { key: key.clone() },
            // A listing of a missing prefix is empty, not an error: a 404 there is something else.
            None => io_error(op, target, err),
        },
        // A 409 outside a conditional create: a write conflicting with one in flight (SPEC §10.1.2), retryable.
        object_store::Error::AlreadyExists { .. } => transient(op, target, err),
        object_store::Error::PermissionDenied { .. }
        | object_store::Error::Unauthenticated { .. } => Error::Io {
            op,
            target: target.to_owned(),
            source: io::Error::new(io::ErrorKind::PermissionDenied, err),
        },
        object_store::Error::NotSupported { .. } | object_store::Error::NotImplemented { .. } => {
            Error::Unsupported { op }
        }
        other if is_transient(&other) => transient(op, target, other),
        other => io_error(op, target, other),
    }
}

/// The HTTP status of the response `err` came from, if it came from one.
pub(crate) fn status(err: &(dyn StdError + 'static)) -> Option<u16> {
    let mut next: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(err) = next {
        if let Some(retry) = err.downcast_ref::<RetryError>() {
            return retry.status().map(|status| status.as_u16());
        }
        next = err.source();
    }
    None
}

/// A failure to run the call at all (the I/O thread stopped, a fork): `Io`, never retried.
pub(crate) fn stopped(op: Op, target: &str, stopped: Stopped) -> Error {
    Error::Io {
        op,
        target: target.to_owned(),
        source: stopped.into(),
    }
}

pub(crate) fn transient(op: Op, target: &str, err: impl StdError + Send + Sync + 'static) -> Error {
    Error::Transient {
        op,
        target: target.to_owned(),
        source: Box::new(err),
    }
}

fn io_error(op: Op, target: &str, err: object_store::Error) -> Error {
    Error::Io {
        op,
        target: target.to_owned(),
        source: io::Error::other(err),
    }
}

/// Whether the error may go away if repeated: a 5xx other than 501, a 429 or a 408 response; a request that never got a
/// response (connecting, sending, a timeout, a cut-off transfer). A response the server refused for its content
/// (another 4xx), a 501 (the call is not implemented there) and a redirect with no `Location` (S3's answer to a
/// bucket in another region than the store's) are not.
fn is_transient(err: &(dyn StdError + 'static)) -> bool {
    let mut next: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(err) = next {
        if let Some(retry) = err.downcast_ref::<RetryError>() {
            return match retry.status() {
                Some(status) => {
                    (status.is_server_error() && status.as_u16() != 501)
                        || status.as_u16() == 429
                        || status.as_u16() == 408
                }
                // No status: a request that got no response (its cause tells), or a redirect without `Location`, which
                // has no cause and is not transient.
                None => retry.source().is_none_or(is_transient_cause),
            };
        }
        if let Some(http) = err.downcast_ref::<HttpError>() {
            return transient_http(http.kind());
        }
        next = err.source();
    }
    false
}

fn is_transient_cause(err: &(dyn StdError + 'static)) -> bool {
    let mut next: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(err) = next {
        if let Some(http) = err.downcast_ref::<HttpError>() {
            return transient_http(http.kind());
        }
        if let Some(io) = err.downcast_ref::<io::Error>() {
            return !matches!(
                io.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::PermissionDenied
            );
        }
        next = err.source();
    }
    // No transport error below: object_store's bare redirect (a misconfigured region), which repeating cannot fix.
    false
}

fn transient_http(kind: HttpErrorKind) -> bool {
    matches!(
        kind,
        HttpErrorKind::Connect
            | HttpErrorKind::Request
            | HttpErrorKind::Timeout
            | HttpErrorKind::Interrupted
    )
}

#[cfg(test)]
mod tests {
    use persia_storage::ErrorKind;

    use super::*;

    fn key() -> Key {
        Key::new("segments/c/1.seg").unwrap()
    }

    fn boxed(message: &str) -> Box<dyn StdError + Send + Sync> {
        message.to_owned().into()
    }

    #[test]
    fn the_variants_map_to_their_kinds() {
        let k = key();
        let cases = [
            (
                object_store::Error::NotFound {
                    path: "p".into(),
                    source: boxed("404"),
                },
                ErrorKind::NotFound,
            ),
            (
                object_store::Error::AlreadyExists {
                    path: "p".into(),
                    source: boxed("409"),
                },
                ErrorKind::Transient,
            ),
            (
                object_store::Error::PermissionDenied {
                    path: "p".into(),
                    source: boxed("403"),
                },
                ErrorKind::Io,
            ),
            (
                object_store::Error::Unauthenticated {
                    path: "p".into(),
                    source: boxed("401"),
                },
                ErrorKind::Io,
            ),
            (
                object_store::Error::NotSupported {
                    source: boxed("no"),
                },
                ErrorKind::Unsupported,
            ),
            (
                object_store::Error::NotImplemented {
                    operation: "x".into(),
                    implementer: "y".into(),
                },
                ErrorKind::Unsupported,
            ),
            (
                object_store::Error::Precondition {
                    path: "p".into(),
                    source: boxed("412"),
                },
                ErrorKind::Io,
            ),
            (
                object_store::Error::Generic {
                    store: "S3",
                    source: boxed("something else"),
                },
                ErrorKind::Io,
            ),
        ];
        for (err, kind) in cases {
            let shown = err.to_string();
            assert_eq!(
                map(err, Op::Get, "segments/c/1.seg", Some(&k)).kind(),
                kind,
                "{shown}"
            );
        }
    }

    #[test]
    fn a_denial_says_so_through_its_io_kind() {
        let err = map(
            object_store::Error::PermissionDenied {
                path: "p".into(),
                source: boxed("403"),
            },
            Op::Put,
            "k",
            Some(&key()),
        );
        let Error::Io { source, .. } = err else {
            panic!("{err:?}")
        };
        assert_eq!(source.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_missing_object_in_a_listing_is_not_not_found() {
        let err = object_store::Error::NotFound {
            path: "p".into(),
            source: boxed("404"),
        };
        assert_eq!(map(err, Op::List, "segments/", None).kind(), ErrorKind::Io);
    }

    #[test]
    fn transport_kinds() {
        for kind in [
            HttpErrorKind::Connect,
            HttpErrorKind::Request,
            HttpErrorKind::Timeout,
            HttpErrorKind::Interrupted,
        ] {
            assert!(transient_http(kind), "{kind:?}");
        }
        for kind in [
            HttpErrorKind::InvalidRequest,
            HttpErrorKind::Decode,
            HttpErrorKind::Unknown,
        ] {
            assert!(!transient_http(kind), "{kind:?}");
        }
        assert!(is_transient_cause(&io::Error::from(
            io::ErrorKind::ConnectionReset
        )));
        assert!(!is_transient_cause(&io::Error::from(
            io::ErrorKind::InvalidInput
        )));
    }

    #[test]
    fn a_stopped_thread_is_io() {
        assert_eq!(
            stopped(Op::Get, "k", Stopped::NoResult).kind(),
            ErrorKind::Io
        );
    }
}
