//! Storage errors (SPEC §10.1).
//!
//! Backends translate their native errors into [`Error`] so callers decide on its [`ErrorKind`] alone, and
//! never inspect backend-specific errors. Above all, a backend decides which failures are [`ErrorKind::Transient`]:
//! that is the only kind [`Error::is_retryable`] accepts.

use core::fmt;
use core::ops::Range;
use std::borrow::Cow;
use std::io;

use crate::key::{InvalidKey, Key};

/// Result alias for this crate.
pub type Result<T, E = Error> = core::result::Result<T, E>;

/// A backend's own error, kept as the source of an [`Error::Transient`].
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// A [`Storage`](crate::Storage) operation, named in errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    /// [`Storage::get`](crate::Storage::get).
    Get,
    /// [`Storage::get_range`](crate::Storage::get_range).
    GetRange,
    /// [`Storage::put`](crate::Storage::put).
    Put,
    /// [`Storage::put_if_absent`](crate::Storage::put_if_absent).
    PutIfAbsent,
    /// [`Storage::get_versioned`](crate::Storage::get_versioned).
    GetVersioned,
    /// [`Storage::put_if_version`](crate::Storage::put_if_version).
    PutIfVersion,
    /// [`Storage::list`](crate::Storage::list).
    List,
    /// [`Storage::delete`](crate::Storage::delete).
    Delete,
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Get => "get",
            Self::GetRange => "get_range",
            Self::Put => "put",
            Self::PutIfAbsent => "put_if_absent",
            Self::GetVersioned => "get_versioned",
            Self::PutIfVersion => "put_if_version",
            Self::List => "list",
            Self::Delete => "delete",
        })
    }
}

/// Errors from a [`Storage`](crate::Storage) backend.
///
/// `target` fields hold the key, or the prefix for [`Op::List`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No object under `key`.
    #[error("object {key} not found")]
    NotFound {
        /// The missing key.
        key: Key,
    },
    /// A compare-and-swap update of `key` lost a race, e.g. renewing the writer lease (SPEC §11.3):
    /// [`Storage::put_if_version`](crate::Storage::put_if_version) found another version. `put_if_absent` reports
    /// [`PutOutcome::AlreadyExists`](crate::PutOutcome::AlreadyExists) instead.
    #[error("conflicting concurrent update of {key}")]
    Conflict {
        /// The contended key.
        key: Key,
    },
    /// A failure that may go away if the operation is repeated: throttling, a timeout, a 5xx response, a transfer
    /// cut off mid-body, or a conditional write that conflicts with one still in flight (S3's 409).
    #[error("transient failure in {op} of {target:?}")]
    Transient {
        /// The failed operation.
        op: Op,
        /// The key or prefix.
        target: String,
        /// The backend's error.
        source: BoxError,
    },
    /// The bytes stored under `key` violate the format.
    #[error("corrupt object {key}")]
    Corrupt {
        /// The corrupt object.
        key: Key,
        /// Where and how decoding failed (absolute offsets).
        source: persia_format::Error,
    },
    /// A ranged read did not return exactly the requested bytes (fewer, e.g. the range extends past the object's
    /// end, or more, e.g. a server that ignored the range).
    /// Corruption: ranges come from committed metadata.
    #[error(
        "read of {key} {}..{} returned {returned} bytes, expected {}",
        requested.start, requested.end, requested.end.saturating_sub(requested.start)
    )]
    ShortRead {
        /// The object read.
        key: Key,
        /// The requested byte range.
        requested: Range<u64>,
        /// How many bytes came back.
        returned: u64,
    },
    /// A local I/O failure.
    #[error("I/O error in {op} of {target:?}")]
    Io {
        /// The failed operation.
        op: Op,
        /// The key or prefix.
        target: String,
        /// The OS error.
        source: io::Error,
    },
    /// The backend refused the caller's credentials for this operation: a 401 or a 403 of an object store. Repeating it
    /// cannot help. A local file's permission error stays [`Error::Io`].
    #[error("access denied in {op} of {target:?}")]
    Denied {
        /// The refused operation.
        op: Op,
        /// The key or prefix.
        target: String,
        /// The backend's error.
        source: BoxError,
    },
    /// A string is not a valid key or prefix.
    #[error(transparent)]
    InvalidKey(#[from] InvalidKey),
    /// The caller asked for an inverted range (`start > end`).
    #[error("invalid range {}..{} of {key}", range.start, range.end)]
    InvalidRange {
        /// The object.
        key: Key,
        /// The requested range.
        range: Range<u64>,
    },
    /// The backend lacks the capability `op` needs (e.g. `put_if_absent` without
    /// [`Capabilities::conditional_put`](crate::Capabilities::conditional_put)).
    #[error("{op} is not supported by this backend: {reason}")]
    Unsupported {
        /// The unsupported operation.
        op: Op,
        /// Why, in the backend's words: what lacks the capability and, when one exists, the option that claims it.
        reason: Cow<'static, str>,
    },
}

/// The class of an [`Error`], which is all a caller should branch on (SPEC §10.1).
///
/// `#[non_exhaustive]`: match with a wildcard arm. A layer that maps kinds checks its table against
/// [`ErrorKind::ALL`] in a test, so a kind added here fails that test until it has a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// [`Error::NotFound`].
    NotFound,
    /// [`Error::Conflict`].
    Conflict,
    /// [`Error::Transient`]: the only retryable kind.
    Transient,
    /// [`Error::Corrupt`] or [`Error::ShortRead`].
    Corrupt,
    /// [`Error::Io`].
    Io,
    /// [`Error::InvalidKey`] or [`Error::InvalidRange`]: a caller error.
    InvalidInput,
    /// [`Error::Unsupported`].
    Unsupported,
    /// [`Error::Denied`].
    Denied,
}

impl ErrorKind {
    /// Every kind.
    pub const ALL: &'static [Self] = &[
        Self::NotFound,
        Self::Conflict,
        Self::Transient,
        Self::Corrupt,
        Self::Io,
        Self::InvalidInput,
        Self::Unsupported,
        Self::Denied,
    ];
}

impl Error {
    /// The error's class.
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::NotFound { .. } => ErrorKind::NotFound,
            Self::Conflict { .. } => ErrorKind::Conflict,
            Self::Transient { .. } => ErrorKind::Transient,
            Self::Corrupt { .. } | Self::ShortRead { .. } => ErrorKind::Corrupt,
            Self::Io { .. } => ErrorKind::Io,
            Self::InvalidKey(_) | Self::InvalidRange { .. } => ErrorKind::InvalidInput,
            Self::Unsupported { .. } => ErrorKind::Unsupported,
            Self::Denied { .. } => ErrorKind::Denied,
        }
    }

    /// Whether the stored data is corrupt.
    pub fn is_corruption(&self) -> bool {
        self.kind() == ErrorKind::Corrupt
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::causes::Causes;

    fn key() -> Key {
        Key::new("segments/c/1.seg").unwrap()
    }

    #[allow(clippy::reversed_empty_ranges)] // an inverted range is one of the errors
    fn all() -> Vec<(Error, ErrorKind)> {
        let corrupt = persia_format::Error::Corrupt {
            offset: 7,
            reason: persia_format::Corruption::OverlongVarint,
        };
        vec![
            (Error::NotFound { key: key() }, ErrorKind::NotFound),
            (Error::Conflict { key: key() }, ErrorKind::Conflict),
            (
                Error::Transient {
                    op: Op::Get,
                    target: "k".into(),
                    source: "503 slow down".into(),
                },
                ErrorKind::Transient,
            ),
            (
                Error::Corrupt {
                    key: key(),
                    source: corrupt,
                },
                ErrorKind::Corrupt,
            ),
            (
                Error::ShortRead {
                    key: key(),
                    requested: 10..20,
                    returned: 4,
                },
                ErrorKind::Corrupt,
            ),
            (
                Error::Io {
                    op: Op::Put,
                    target: "k".into(),
                    source: io::Error::other("disk full"),
                },
                ErrorKind::Io,
            ),
            (
                Key::new("../x").unwrap_err().into(),
                ErrorKind::InvalidInput,
            ),
            (
                Error::InvalidRange {
                    key: key(),
                    range: 5..4,
                },
                ErrorKind::InvalidInput,
            ),
            (
                Error::Unsupported {
                    op: Op::PutIfAbsent,
                    reason: "no conditional create".into(),
                },
                ErrorKind::Unsupported,
            ),
            (
                Error::Denied {
                    op: Op::List,
                    target: "segments/".into(),
                    source: "403".into(),
                },
                ErrorKind::Denied,
            ),
        ]
    }

    #[test]
    fn every_kind_is_listed_once_and_has_a_variant() {
        let listed: std::collections::HashSet<_> = ErrorKind::ALL.iter().copied().collect();
        assert_eq!(listed.len(), ErrorKind::ALL.len(), "a kind twice");
        let made: std::collections::HashSet<_> = all().iter().map(|(_, kind)| *kind).collect();
        assert_eq!(made, listed);
    }

    #[test]
    fn every_variant_has_its_kind() {
        for (err, kind) in all() {
            assert_eq!(err.kind(), kind, "{}", Causes(&err));
            assert_eq!(
                err.is_corruption(),
                kind == ErrorKind::Corrupt,
                "{}",
                Causes(&err)
            );
        }
    }

    #[test]
    fn messages_name_the_object() {
        let texts: Vec<String> = all().iter().map(|(e, _)| e.to_string()).collect();
        assert_eq!(
            texts,
            [
                "object segments/c/1.seg not found",
                "conflicting concurrent update of segments/c/1.seg",
                r#"transient failure in get of "k""#,
                "corrupt object segments/c/1.seg",
                "read of segments/c/1.seg 10..20 returned 4 bytes, expected 10",
                r#"I/O error in put of "k""#,
                r#"invalid key "../x": '.' or '..' segment"#,
                "invalid range 5..4 of segments/c/1.seg",
                "put_if_absent is not supported by this backend: no conditional create",
                r#"access denied in list of "segments/""#,
            ]
        );
        // A cause is the source, and stays out of the message (ROADMAP 10.5.58): the chain joined holds it once.
        let chains: Vec<String> = all()
            .iter()
            .filter(|(e, _)| std::error::Error::source(e).is_some())
            .map(|(e, _)| Causes(e).to_string())
            .collect();
        assert_eq!(
            chains,
            [
                r#"transient failure in get of "k": 503 slow down"#,
                "corrupt object segments/c/1.seg: corrupt data at offset 7: overlong varint (non-canonical encoding)",
                r#"I/O error in put of "k": disk full"#,
                r#"access denied in list of "segments/": 403"#,
            ]
        );
    }

    // The engine and server move errors across threads and into `anyhow`.
    #[test]
    fn error_is_send_sync_static() {
        fn assert<E: std::error::Error + Send + Sync + 'static>() {}
        assert::<Error>();
    }
}
