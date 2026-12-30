//! Errors of the single-file container (SPEC §4).

use core::fmt;
use std::io;
use std::path::PathBuf;

/// Result alias for the container.
pub type Result<T, E = Error> = core::result::Result<T, E>;

/// Why a container cannot be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnlyReason {
    /// It was opened with [`Mode::ReadOnly`](super::Mode::ReadOnly).
    OpenedReadOnly,
    /// Its header sets `rocompat_flags` bits this build does not know (SPEC §4.2): it may be read, not written.
    UnknownRocompatFlags {
        /// The unknown bits only.
        flags: u64,
    },
}

impl fmt::Display for ReadOnlyReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OpenedReadOnly => f.write_str("opened read-only"),
            Self::UnknownRocompatFlags { flags } => {
                write!(f, "unknown read-only-compatible feature flags {flags:#x}")
            }
        }
    }
}

/// Errors from a [`Container`](super::Container).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file system failed.
    #[error("I/O error in container {op}")]
    Io {
        /// What the container was doing.
        op: &'static str,
        /// The OS error.
        source: io::Error,
    },
    /// A `persia_format` decode error: mostly the container's bytes violate the format, or use a format or feature this
    /// build does not support ([`persia_format::Error::Corrupt`] or [`persia_format::Error::Unsupported`]), but also
    /// an allocation that failed while decompressing a payload ([`persia_format::Error::OutOfMemory`], from
    /// [`Container::read_frame`](super::Container::read_frame)); [`Error::is_corruption`] tells them apart.
    #[error(transparent)]
    Format(#[from] persia_format::Error),
    /// The frames after the committed `log_end` end in corruption (SPEC §4.4), and a read-write open may not
    /// discard what follows (ADR-0014): a valid frame there may hold an acknowledged write (`acknowledged`), or (with
    /// `acknowledged` `None`) the bytes cannot be quarantined because the container was not opened by path, or the
    /// search for such frames exceeded its read budget. A
    /// read-only open can still read the committed state; [`Repair::Quarantine`](super::Repair::Quarantine) moves the
    /// bytes into a quarantine file and opens with what precedes them.
    // The text ends with what failed, so that the cause a printer of the chain puts after it reads as its cause.
    #[error(
        "frames after the last commit are corrupt at offset {offset}{} (open read-only to read the committed \
         state, or repair it with Repair::Quarantine)",
        acknowledged.map_or_default(|at| format!(", and the valid frame at {at} may hold acknowledged writes"))
    )]
    CorruptTail {
        /// Where the valid frames end.
        offset: u64,
        /// Why the frame there was rejected.
        source: persia_format::Error,
        /// The first later frame that may hold an acknowledged write, if one was found.
        acknowledged: Option<u64>,
    },
    /// Another handle, in this process or another, holds the writer lock (SPEC §8.4).
    #[error("container is locked by another writer")]
    Locked,
    /// [`Container::create`](super::Container::create) found a file at the path; it never replaces one (SPEC §4.7).
    #[error("{} already exists", path.display())]
    AlreadyExists {
        /// The container path.
        path: PathBuf,
    },
    /// A write was attempted on a container that cannot be written.
    #[error("container is read-only: {reason}")]
    ReadOnly {
        /// Why.
        reason: ReadOnlyReason,
    },
    /// An earlier write, truncation or sync failed, so what reached the disk is unknown (after a failed `fsync` the
    /// OS may have dropped the data). Every later write fails; reopening runs recovery, which decides what survived.
    #[error("an earlier write or sync of the container failed; reopen it to recover")]
    Poisoned,
    /// The path this container was opened at names no file, or another one: it was moved, removed or replaced from
    /// outside while a writer had it open (SPEC §4.5.3). Nothing was written, and the handle is not poisoned: it
    /// writes again once the path names its file.
    #[error("{} no longer names this container: it was moved, removed or replaced from outside", path.display())]
    Moved {
        /// The canonical path of the open.
        path: PathBuf,
    },
    /// The file does not end where this container's frames do: it was cut or grown from outside while a writer had it
    /// open (SPEC §4.5.3). Nothing was written, and the handle is not poisoned.
    #[error(
        "the container's frames end at {end} and its file at {len}: it was cut or grown from outside"
    )]
    LengthChanged {
        /// Where the frames end.
        end: u64,
        /// The file's length now.
        len: u64,
    },
    /// The caller passed an argument the container cannot accept.
    #[error("invalid argument: {0}")]
    InvalidInput(String),
    /// [`Container::compact`](super::Container::compact) renamed the new file over the container, but syncing the
    /// directory failed, so the rename may not be durable. The handle now works on the new file and is poisoned:
    /// reopen it. `relocation` says where the frames moved; offsets from before the compaction must not be used on
    /// this handle.
    #[error("compacted the container; reopen it, since syncing its directory failed")]
    CompactedNotDurable {
        /// Where compaction moved each frame.
        relocation: super::Relocation,
        /// The OS error.
        source: io::Error,
    },
    /// Reading a whole frame ([`Container::read_frame`](super::Container::read_frame), compaction) needed a buffer of
    /// `bytes` bytes that could not be allocated. Recovery reads in bounded chunks and never needs one.
    #[error("cannot allocate {bytes} bytes to read the container")]
    OutOfMemory {
        /// The requested size.
        bytes: u64,
    },
    /// A frame could not be encoded (e.g. a bad compression level).
    #[error(transparent)]
    Encode(#[from] persia_format::EncodeError),
}

/// The class of a container [`Error`]: what a layer above maps from, so that it never reads a variant's name. Not
/// `#[non_exhaustive]`: a new class is a compile error where kinds are mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// [`Error::Io`]: the file system failed.
    Io,
    /// [`Error::CompactedNotDurable`]: a compaction's rename may not be durable, and the handle is poisoned.
    CompactedNotDurable,
    /// The stored bytes are corrupt: [`Error::CorruptTail`], [`Error::LengthChanged`], or [`Error::Format`] of a
    /// corruption.
    Corrupt,
    /// [`Error::Format`] of a valid input of a format or feature this build does not read.
    Unsupported,
    /// [`Error::OutOfMemory`], or [`Error::Format`] of a failed allocation.
    OutOfMemory,
    /// [`Error::Format`] of an argument a format reader cannot take: only a bug in the layers between causes it.
    FormatInput,
    /// [`Error::Locked`]: another handle holds the writer lock.
    Locked,
    /// [`Error::Moved`]: the path names no file, or another one.
    Moved,
    /// [`Error::AlreadyExists`].
    AlreadyExists,
    /// [`Error::ReadOnly`].
    ReadOnly,
    /// [`Error::Poisoned`].
    Poisoned,
    /// [`Error::InvalidInput`]: a caller error.
    InvalidInput,
    /// [`Error::Encode`]: a frame could not be encoded.
    Encode,
}

impl Error {
    /// The error's class.
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Io { .. } => ErrorKind::Io,
            Self::CompactedNotDurable { .. } => ErrorKind::CompactedNotDurable,
            Self::CorruptTail { .. } | Self::LengthChanged { .. } => ErrorKind::Corrupt,
            Self::Format(e) => match e.kind() {
                persia_format::ErrorKind::Corrupt => ErrorKind::Corrupt,
                persia_format::ErrorKind::Unsupported => ErrorKind::Unsupported,
                persia_format::ErrorKind::OutOfMemory => ErrorKind::OutOfMemory,
                persia_format::ErrorKind::InvalidInput => ErrorKind::FormatInput,
            },
            Self::Locked => ErrorKind::Locked,
            Self::Moved { .. } => ErrorKind::Moved,
            Self::AlreadyExists { .. } => ErrorKind::AlreadyExists,
            Self::ReadOnly { .. } => ErrorKind::ReadOnly,
            Self::Poisoned => ErrorKind::Poisoned,
            Self::InvalidInput(_) => ErrorKind::InvalidInput,
            Self::OutOfMemory { .. } => ErrorKind::OutOfMemory,
            Self::Encode(_) => ErrorKind::Encode,
        }
    }

    /// Whether the stored bytes are corrupt.
    pub fn is_corruption(&self) -> bool {
        match self {
            Self::Format(err) => err.is_corruption(),
            Self::CorruptTail { .. } | Self::LengthChanged { .. } => true,
            _ => false,
        }
    }

    /// Whether [`Container::check_unchanged`](super::Container::check_unchanged) refused a write: the file was moved,
    /// removed, replaced, cut or grown from outside. Nothing was written.
    pub fn is_changed_outside(&self) -> bool {
        matches!(self, Self::Moved { .. } | Self::LengthChanged { .. })
    }

    pub(super) fn io(op: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { op, source }
    }

    /// This error of `op`, after which removing `path` failed too (`cleanup`): an I/O error of `op` whose text holds
    /// both, each with its causes. They go into the text because the error is a new one (ROADMAP 10.5.58).
    pub(super) fn removal_also_failed(
        self,
        op: &'static str,
        path: &std::path::Path,
        cleanup: &io::Error,
    ) -> Self {
        Self::Io {
            op,
            source: io::Error::other(format!(
                "{}; removing {} also failed: {}",
                crate::causes::Causes(&self),
                path.display(),
                crate::causes::Causes(cleanup)
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::causes::Causes;

    #[test]
    fn every_variant_has_its_kind() {
        let corrupt = persia_format::Error::Corrupt {
            offset: 9,
            reason: persia_format::Corruption::BadFrameMagic,
        };
        let unsupported = persia_format::Error::Unsupported {
            offset: 0,
            reason: persia_format::Unsupported::FormatMajor {
                major: 9,
                supported: 1,
            },
        };
        let rows = [
            (
                ErrorKind::Io,
                Error::io("sync")(io::Error::other("disk gone")),
            ),
            (
                ErrorKind::CompactedNotDurable,
                Error::CompactedNotDurable {
                    relocation: super::super::Relocation {
                        moved: Vec::new(),
                        wal_start: 0,
                    },
                    source: io::Error::other("dir sync"),
                },
            ),
            (
                ErrorKind::Corrupt,
                Error::CorruptTail {
                    offset: 9,
                    source: corrupt.clone(),
                    acknowledged: None,
                },
            ),
            (ErrorKind::Corrupt, Error::Format(corrupt)),
            (ErrorKind::Unsupported, Error::Format(unsupported)),
            (
                ErrorKind::OutOfMemory,
                Error::Format(persia_format::Error::OutOfMemory { bytes: None }),
            ),
            (ErrorKind::OutOfMemory, Error::OutOfMemory { bytes: 9 }),
            (
                ErrorKind::FormatInput,
                Error::Format(persia_format::Error::OutOfBounds { index: 1, len: 0 }),
            ),
            (ErrorKind::Locked, Error::Locked),
            (
                ErrorKind::Moved,
                Error::Moved {
                    path: PathBuf::from("x"),
                },
            ),
            (ErrorKind::Corrupt, Error::LengthChanged { end: 9, len: 4 }),
            (
                ErrorKind::AlreadyExists,
                Error::AlreadyExists {
                    path: PathBuf::from("x"),
                },
            ),
            (
                ErrorKind::ReadOnly,
                Error::ReadOnly {
                    reason: ReadOnlyReason::OpenedReadOnly,
                },
            ),
            (ErrorKind::Poisoned, Error::Poisoned),
            (ErrorKind::InvalidInput, Error::InvalidInput("x".into())),
            (
                ErrorKind::Encode,
                Error::Encode(persia_format::EncodeError::NotStrictlyIncreasing { index: 1 }),
            ),
        ];
        for (kind, error) in rows {
            assert_eq!(error.kind(), kind, "{}", Causes(&error));
            assert_eq!(
                error.is_corruption(),
                kind == ErrorKind::Corrupt,
                "{}",
                Causes(&error)
            );
        }
    }

    #[test]
    fn corruption_classes() {
        let corrupt = persia_format::Error::Corrupt {
            offset: 9,
            reason: persia_format::Corruption::BadFrameMagic,
        };
        assert!(Error::Format(corrupt.clone()).is_corruption());
        assert!(
            Error::CorruptTail {
                offset: 9,
                source: corrupt,
                acknowledged: Some(64),
            }
            .is_corruption()
        );
        for err in [
            Error::Locked,
            Error::Poisoned,
            Error::InvalidInput("x".into()),
            Error::ReadOnly {
                reason: ReadOnlyReason::OpenedReadOnly,
            },
            Error::io("sync")(io::Error::other("disk gone")),
        ] {
            assert!(!err.is_corruption(), "{}", Causes(&err));
        }
    }

    #[test]
    fn messages() {
        let ro = Error::ReadOnly {
            reason: ReadOnlyReason::UnknownRocompatFlags { flags: 0x10 },
        };
        assert_eq!(
            ro.to_string(),
            "container is read-only: unknown read-only-compatible feature flags 0x10"
        );
        // A cause is the source, and stays out of the message (ROADMAP 10.5.58): the chain joined holds it once.
        let corrupt = persia_format::Error::Corrupt {
            offset: 9,
            reason: persia_format::Corruption::BadFrameMagic,
        };
        let cases = [
            (
                Error::io("sync")(io::Error::other("disk gone")),
                "I/O error in container sync",
                "disk gone",
            ),
            (
                Error::CorruptTail {
                    offset: 9,
                    source: corrupt.clone(),
                    acknowledged: Some(4096),
                },
                "frames after the last commit are corrupt at offset 9, and the valid frame at 4096 may hold \
                 acknowledged writes (open read-only to read the committed state, or repair it with \
                 Repair::Quarantine)",
                "corrupt data at offset 9: bad frame magic",
            ),
            (
                Error::CompactedNotDurable {
                    relocation: super::super::Relocation {
                        moved: Vec::new(),
                        wal_start: 0,
                    },
                    source: io::Error::other("dir sync"),
                },
                "compacted the container; reopen it, since syncing its directory failed",
                "dir sync",
            ),
        ];
        for (error, text, cause) in cases {
            assert_eq!(error.to_string(), text);
            assert_eq!(Causes(&error).to_string(), format!("{text}: {cause}"));
        }
    }

    /// A failed removal after an error keeps both, each with its causes: the new error has no other way to them.
    #[test]
    fn a_failed_removal_keeps_both_errors_with_their_causes() {
        let err = Error::io("write")(io::Error::other("disk full")).removal_also_failed(
            "compact",
            std::path::Path::new("/db/app.persia.compact"),
            &io::Error::other("busy"),
        );
        assert!(matches!(&err, Error::Io { op: "compact", .. }), "{err:?}");
        assert_eq!(
            Causes(&err).to_string(),
            "I/O error in container compact: I/O error in container write: disk full; removing \
             /db/app.persia.compact also failed: busy"
        );
    }

    #[test]
    fn error_is_send_sync_static() {
        fn assert<E: std::error::Error + Send + Sync + 'static>() {}
        assert::<Error>();
    }
}
