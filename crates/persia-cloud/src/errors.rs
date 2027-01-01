//! `object_store`'s errors as the kinds of SPEC §10.1 (the table of SPEC §10.1.2). The library's error is read to
//! classify it, then dropped: what a storage error carries is a [`Cause`] in Persia's words, with no response body,
//! request URL, header or library text, any of which could hold a credential (SPEC §10.1.2, Errors).

use std::error::Error as StdError;
use std::fmt;
use std::io;

use object_store::RetryError;
use object_store::client::{HttpError, HttpErrorKind};
use persia_storage::{CloudProvider, Error, Key, Op};

use crate::driver::Stopped;
use crate::error_body::{self, Missing};
use crate::service::Transport;

/// What went wrong with a cloud request, in Persia's words: the HTTP status or, for a request that got no response,
/// the transport's failure and the operating system's error kind, and the class of the library's error. The
/// operation and the key are the storage error's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cause {
    /// The library error's variant (`NotFound`, `Generic`, ...).
    class: &'static str,
    status: Option<u16>,
    /// The provider's error code, one of Persia's list ([`error_body::KNOWN`]).
    code: Option<&'static str>,
    /// Whether the provider gave a code that is not on that list; its text is not kept.
    unknown_code: bool,
    http: Option<HttpErrorKind>,
    /// The transport's failure in Persia's words, when it came from Persia's HTTP service.
    what: Option<&'static str>,
    io: Option<io::ErrorKind>,
}

impl Cause {
    /// Reads `err` (its variant and its causes) and keeps only what Persia may show.
    pub(crate) fn of(err: &object_store::Error) -> Self {
        let mut cause = Self {
            class: class(err),
            status: status(err),
            code: code(err),
            unknown_code: retry_error(err)
                .and_then(RetryError::body)
                .is_some_and(error_body::names_an_unknown_code),
            http: None,
            what: None,
            io: None,
        };
        let mut next: Option<&(dyn StdError + 'static)> = Some(err);
        while let Some(err) = next {
            if let Some(http) = err.downcast_ref::<HttpError>() {
                cause.http.get_or_insert(http.kind());
            }
            if let Some(transport) = err.downcast_ref::<Transport>() {
                cause.what.get_or_insert(transport.what());
                if let Some(io) = transport.io() {
                    cause.io.get_or_insert(io);
                }
            }
            if let Some(io) = err.downcast_ref::<io::Error>() {
                cause.io.get_or_insert(io.kind());
            }
            next = err.source();
        }
        cause
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.status, self.http) {
            (Some(status), _) => {
                write!(f, "HTTP {status}")?;
                if let Some(code) = self.code {
                    write!(f, " {code}")?;
                } else if self.unknown_code {
                    f.write_str(" with a code Persia does not know")?;
                }
            }
            (None, Some(http)) => {
                write!(f, "no response ({http:?}")?;
                if let Some(what) = self.what {
                    write!(f, ": {what}")?;
                }
                // Transport's own text already ends with the OS's error kind.
                if let (Some(io), None) = (self.io, self.what) {
                    write!(f, ": {io}")?;
                }
                f.write_str(")")?;
            }
            (None, None) => f.write_str("no HTTP status")?,
        }
        write!(f, " [{}]", self.class)
    }
}

impl StdError for Cause {}

/// The bucket of a store, or Azure's container: what a 404 may say does not exist (SPEC §10.1.2, Errors).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bucket {
    pub(crate) provider: CloudProvider,
    /// The bucket's name; `account/container` on Azure.
    pub(crate) name: String,
}

impl fmt::Display for Bucket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.provider {
            CloudProvider::Azure => "container",
            _ => "bucket",
        };
        write!(f, "the {} {what} {:?}", self.provider, self.name)
    }
}

/// A 404 that is about the store's bucket and not about an object: the cause of an `Io` error that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MissingBucket {
    bucket: Bucket,
    /// Whether the provider said so by its code. A write or a listing answered 404 without one can be about nothing
    /// else on the three providers, but an endpoint that is not one of them may answer it for another reason.
    said: bool,
    cause: Cause,
}

impl fmt::Display for MissingBucket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = if self.said { "does" } else { "may" };
        write!(f, "{} {verb} not exist: {}", self.bucket, self.cause)
    }
}

impl StdError for MissingBucket {}

/// The variant of `err`, by name.
fn class(err: &object_store::Error) -> &'static str {
    match err {
        object_store::Error::Generic { .. } => "Generic",
        object_store::Error::NotFound { .. } => "NotFound",
        object_store::Error::InvalidPath { .. } => "InvalidPath",
        object_store::Error::JoinError { .. } => "JoinError",
        object_store::Error::NotSupported { .. } => "NotSupported",
        object_store::Error::AlreadyExists { .. } => "AlreadyExists",
        object_store::Error::Precondition { .. } => "Precondition",
        object_store::Error::NotModified { .. } => "NotModified",
        object_store::Error::NotImplemented { .. } => "NotImplemented",
        object_store::Error::PermissionDenied { .. } => "PermissionDenied",
        object_store::Error::Unauthenticated { .. } => "Unauthenticated",
        object_store::Error::UnknownConfigurationKey { .. } => "UnknownConfigurationKey",
        _ => "Other",
    }
}

/// `err`, from operation `op` on `target` (a key, or the prefix of a listing), as a storage error. `key` is the key
/// a `NotFound` names: `None` for a listing and for a write, where a missing object is not an error. `bucket` is where
/// the request went.
pub(crate) fn map(
    err: object_store::Error,
    op: Op,
    target: &str,
    key: Option<&Key>,
    bucket: &Bucket,
) -> Error {
    let cause = Cause::of(&err);
    // By its code, whatever the library makes of the response: Azure answers a whole batch with it.
    if cause.status == Some(404) && cause.code.map(error_body::missing) == Some(Missing::Bucket) {
        return missing_bucket(op, target, cause, bucket, true);
    }
    // By its status too: the library has a refusal's variant for some requests only, not for an Azure delete nor for
    // the endpoints credentials come from.
    if matches!(cause.status, Some(401 | 403)) {
        return denied(op, target, cause);
    }
    match err {
        object_store::Error::NotFound { .. } => not_found(op, target, key, cause, bucket),
        // A 409 outside a conditional create: a write conflicting with one in flight (SPEC §10.1.2), retryable.
        object_store::Error::AlreadyExists { .. } => transient(op, target, cause),
        object_store::Error::PermissionDenied { .. }
        | object_store::Error::Unauthenticated { .. } => denied(op, target, cause),
        object_store::Error::NotSupported { .. } | object_store::Error::NotImplemented { .. } => {
            Error::Unsupported {
                op,
                reason: "the provider's library does not implement it".into(),
            }
        }
        other if is_transient(&other) => transient(op, target, cause),
        _ => io_error(op, target, cause),
    }
}

/// A 404 whose code, if any, is not a missing bucket's (SPEC §10.1.2, Errors): `NotFound` where an object was read or
/// deleted, unless the code is about something else. A missing bucket is never `NotFound`, which a caller takes for the
/// object's absence and a delete for its success.
fn not_found(op: Op, target: &str, key: Option<&Key>, cause: Cause, bucket: &Bucket) -> Error {
    match (key, cause.code.map(error_body::missing)) {
        // The server named a reason, and not that the object is missing (S3's `NoSuchAccessPoint`): taken for the
        // object's absence it would make a delete succeed and a database look empty.
        (Some(_), None) if cause.unknown_code => io_error(op, target, cause),
        // No code: a HEAD has no body, and an emulator another one.
        (Some(key), None | Some(Missing::Object)) => Error::NotFound { key: key.clone() },
        // A listing of a missing prefix is empty, and a write needs no object: what is missing is the bucket.
        (None, None) => missing_bucket(op, target, cause, bucket, false),
        // A code that is about something else (Azure's `ResourceNotFound`, for a request without credentials).
        (_, Some(_)) => io_error(op, target, cause),
    }
}

fn missing_bucket(op: Op, target: &str, cause: Cause, bucket: &Bucket, said: bool) -> Error {
    Error::Io {
        op,
        target: target.to_owned(),
        source: io::Error::other(MissingBucket {
            bucket: bucket.clone(),
            said,
            cause,
        }),
    }
}

/// Whether `err` is the `Io` of a missing bucket: nothing more to ask the provider about the object.
pub(crate) fn is_missing_bucket(err: &Error) -> bool {
    let Error::Io { source, .. } = err else {
        return false;
    };
    source
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<MissingBucket>())
        .is_some()
}

/// The provider's error code in the body of the response `err` came from, if it is one this crate knows.
pub(crate) fn code(err: &(dyn StdError + 'static)) -> Option<&'static str> {
    retry_error(err)?.body().and_then(error_body::code)
}

/// The HTTP status of the response `err` came from, if it came from one.
pub(crate) fn status(err: &(dyn StdError + 'static)) -> Option<u16> {
    retry_error(err)?.status().map(|status| status.as_u16())
}

/// The library's error for a response it gave up on, in `err`'s causes.
fn retry_error<'a>(err: &'a (dyn StdError + 'static)) -> Option<&'a RetryError> {
    let mut next: Option<&'a (dyn StdError + 'static)> = Some(err);
    while let Some(err) = next {
        if let Some(retry) = err.downcast_ref::<RetryError>() {
            return Some(retry);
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

fn denied(op: Op, target: &str, cause: Cause) -> Error {
    Error::Denied {
        op,
        target: target.to_owned(),
        source: Box::new(cause),
    }
}

fn io_error(op: Op, target: &str, cause: Cause) -> Error {
    Error::Io {
        op,
        target: target.to_owned(),
        source: io::Error::other(cause),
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

    fn bucket() -> Bucket {
        Bucket {
            provider: CloudProvider::S3,
            name: "b".to_owned(),
        }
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
                ErrorKind::Denied,
            ),
            (
                object_store::Error::Unauthenticated {
                    path: "p".into(),
                    source: boxed("401"),
                },
                ErrorKind::Denied,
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
                map(err, Op::Get, "segments/c/1.seg", Some(&k), &bucket()).kind(),
                kind,
                "{shown}"
            );
        }
    }

    #[test]
    fn a_denial_is_denied_and_never_retried() {
        let err = map(
            object_store::Error::PermissionDenied {
                path: "p".into(),
                source: boxed("403"),
            },
            Op::Put,
            "k",
            Some(&key()),
            &bucket(),
        );
        assert!(!err.is_retryable());
        assert!(
            matches!(&err, Error::Denied { op: Op::Put, target, .. } if target == "k"),
            "{err:?}"
        );
    }

    #[test]
    fn a_missing_object_in_a_listing_is_not_not_found() {
        let err = object_store::Error::NotFound {
            path: "p".into(),
            source: boxed("404"),
        };
        assert_eq!(
            map(err, Op::List, "segments/", None, &bucket()).kind(),
            ErrorKind::Io
        );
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

    /// The text of `err` and of every cause under it, as a facade printing the whole chain shows it.
    fn chain_text(err: &(dyn StdError + 'static)) -> String {
        use std::fmt::Write as _;
        let mut text = String::new();
        let mut next = Some(err);
        while let Some(err) = next {
            write!(text, "{err} | {err:?} | ").unwrap();
            next = err.source();
        }
        text
    }

    #[test]
    fn no_library_text_reaches_a_storage_error() {
        let k = key();
        let leak = "FAKE-BODY <Code>X</Code> https://host/bucket/k?sig=FAKE-SIG";
        let cases = [
            object_store::Error::NotFound {
                path: "FAKE-path".into(),
                source: boxed(leak),
            },
            object_store::Error::AlreadyExists {
                path: "FAKE-path".into(),
                source: boxed(leak),
            },
            object_store::Error::PermissionDenied {
                path: "FAKE-path".into(),
                source: boxed(leak),
            },
            object_store::Error::Unauthenticated {
                path: "FAKE-path".into(),
                source: boxed(leak),
            },
            object_store::Error::Precondition {
                path: "FAKE-path".into(),
                source: boxed(leak),
            },
            object_store::Error::Generic {
                store: "S3",
                source: boxed(leak),
            },
            object_store::Error::Generic {
                store: "S3",
                source: Box::new(HttpError::new(
                    HttpErrorKind::Connect,
                    io::Error::new(io::ErrorKind::ConnectionRefused, leak),
                )),
            },
        ];
        for (err, list) in cases.into_iter().flat_map(|err| {
            let again = object_store::Error::Generic {
                store: "x",
                source: boxed(&err.to_string()),
            };
            [(err, false), (again, true)]
        }) {
            let class = class(&err);
            let mapped = map(err, Op::Get, k.as_str(), (!list).then_some(&k), &bucket());
            let text = chain_text(&mapped);
            assert!(!text.contains("FAKE"), "{text}");
            assert!(!text.contains("https:"), "{text}");
            if mapped.kind() != ErrorKind::NotFound {
                assert!(text.contains(class), "{text}");
            }
        }
    }

    #[test]
    fn a_cause_says_the_transport_and_the_os_kind() {
        let err = object_store::Error::Generic {
            store: "S3",
            source: Box::new(HttpError::new(
                HttpErrorKind::Connect,
                io::Error::new(io::ErrorKind::ConnectionRefused, "FAKE"),
            )),
        };
        assert_eq!(
            Cause::of(&err).to_string(),
            "no response (Connect: connection refused) [Generic]"
        );
        let err = object_store::Error::Generic {
            store: "S3",
            source: boxed("FAKE"),
        };
        assert_eq!(Cause::of(&err).to_string(), "no HTTP status [Generic]");
    }

    #[test]
    fn a_stopped_thread_is_io() {
        assert_eq!(
            stopped(Op::Get, "k", Stopped::NoResult).kind(),
            ErrorKind::Io
        );
    }
}
