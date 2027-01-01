//! Errors of the blob store.

use persia_format::BlobId;
use persia_format::blob::BlobRefDefect;

use crate::manifest::UploadId;

/// Result alias for this crate.
pub type Result<T, E = Error> = core::result::Result<T, E>;

/// Errors produced by the blob store.
///
/// Errors about stored bytes name the encoding they were read as (`"blob manifest"`, SPEC §9.1.1), so later
/// encodings of this crate (the pack file, SPEC §9.3) share the variants.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A chunk size or a blob size breaks a rule of SPEC §9.1: the chunk size is outside `1..=64 MiB`, or the blob
    /// needs more than `u32::MAX` chunks of it.
    #[error("invalid chunking: {0}")]
    InvalidChunking(BlobRefDefect),
    /// A writer's chunk size is below [`ChunkSize::MIN`](crate::ChunkSize::MIN) (SPEC §9.2): its blob manifest would
    /// need 4 bytes per chunk, 16 GiB for a 4 GiB blob at 1 byte. A caller's error; stored bytes are read with the
    /// encoding's range ([`ChunkSize::from_encoding`](crate::ChunkSize::from_encoding)).
    #[error("chunk size {chunk_size} below the minimum {min}")]
    ChunkSizeBelowMin {
        /// The chunk size asked for.
        chunk_size: u32,
        /// [`ChunkSize::MIN`](crate::ChunkSize::MIN).
        min: u32,
    },
    /// Reading the blob's bytes from the caller's reader failed.
    #[error("reading the blob failed")]
    Read(#[source] std::io::Error),
    /// A [`Chunker`](crate::Chunker) that already returned an error was called again.
    #[error("the chunker failed earlier")]
    ChunkerFailed,
    /// Stored bytes break a rule of their encoding.
    #[error("corrupt {encoding}: {what}")]
    Corrupt {
        /// The encoding the bytes were read as, e.g. `"blob manifest"`.
        encoding: &'static str,
        /// What was wrong.
        what: &'static str,
    },
    /// Stored bytes have an encoding version above the one this build reads.
    #[error("{encoding} encoding version {version} is newer than this build reads")]
    UnsupportedVersion {
        /// The encoding the bytes were read as.
        encoding: &'static str,
        /// The version read.
        version: u32,
    },
    /// Stored bytes set `flags` bits this build does not know: a newer writer's layout.
    #[error("{encoding} flags {flags:#x} include bits this build does not know")]
    UnsupportedFlags {
        /// The encoding the bytes were read as.
        encoding: &'static str,
        /// The flags read.
        flags: u32,
    },
    /// A blob manifest the rules of SPEC §9.1.1 do not allow was to be built.
    #[error("invalid blob manifest: {what}")]
    InvalidManifest {
        /// The rule it breaks.
        what: &'static str,
    },

    // The `BlobStore` contract (crate::store, SPEC §9.2–§9.6).
    /// No blob is bound under the id a `BlobRef` names (SPEC §9.6: `get_blob` of a dangling reference fails).
    #[error("blob {blob_id} is not stored")]
    BlobNotFound {
        /// The id looked up.
        blob_id: BlobId,
    },
    /// A range to read is inverted or ends past the blob (a caller's error).
    #[error("range {start}..{end} is not within the blob's {size} bytes")]
    RangeOutOfBounds {
        /// The range's start.
        start: u64,
        /// The range's end.
        end: u64,
        /// The blob's size.
        size: u64,
    },
    /// A chunk was staged again under the same upload and index with other bytes: a staged chunk is never
    /// overwritten (SPEC §9.2, §9.4), so the upload must restart under a new upload id.
    #[error("chunk {index} of upload {upload_id} is already staged with other bytes")]
    StagedChunkConflict {
        /// The upload.
        upload_id: UploadId,
        /// The chunk's index.
        index: u32,
    },
    /// Binding a manifest failed in a way that leaves it unknown whether the manifest was bound (SPEC §9.4: an
    /// error from `put_if_absent`). The caller binds the same manifest again until it gets an answer and never
    /// discards the upload's chunks.
    #[error("whether the blob was bound is unknown")]
    BindOutcomeUnknown(#[source] Box<dyn std::error::Error + Send + Sync + 'static>),
    // -- pack (9.2) --
    /// A read, write, sync or file-system call on the blob pack failed. After a failed write or sync the pack is
    /// poisoned ([`Error::PackPoisoned`]): what reached the disk is unknown until it is reopened (SPEC §4.5). Not so when
    /// it was of the temporary file that a creation or a rewrite makes first (SPEC §9.3).
    #[error("blob pack {op} failed")]
    PackIo {
        /// What was being done.
        op: &'static str,
        /// The OS error.
        #[source]
        source: std::io::Error,
    },
    /// An earlier write or sync of this pack handle failed, so it writes nothing more (SPEC §4.5): reopen it, and its
    /// recovery decides what survived.
    #[error("the blob pack stopped writing after a failed write or sync: reopen it")]
    PackPoisoned,
    /// The pack was opened read-only.
    #[error("the blob pack is open read-only")]
    PackReadOnly,
    /// The pack uses a format version or feature this build does not read (SPEC §4.2 rules, §9.3): upgrade, do not
    /// repair.
    #[error("the blob pack's format is newer than this build reads")]
    PackUnsupported(#[source] persia_format::Error),
    /// [`PackStore::refresh`](crate::PackStore::refresh) found another pack at the path than the one this handle
    /// opened: a pack rewrite (SPEC §9.5) replaced it, so the handle must be reopened (SPEC §18.10).
    #[error("the blob pack was replaced (generation {opened}, now {found}): reopen it")]
    PackReplaced {
        /// The generation this handle opened.
        opened: u64,
        /// The generation the path holds now.
        found: u64,
    },
    /// The path of the pack a writer has open names no file, or another one: it was moved, removed or replaced from
    /// outside (SPEC §9.3, §4.5.3). Nothing was written, and the handle is not poisoned.
    #[error("{} no longer names this blob pack: it was moved, removed or replaced from outside", path.display())]
    PackMoved {
        /// The pack's path.
        path: std::path::PathBuf,
    },
    /// The pack's header names another database than the one opening it (its `db_uuid` differs from the
    /// container's): a pack copied beside another database's container. Its blobs are not this database's.
    #[error("the blob pack belongs to another database")]
    PackOfAnotherDatabase {
        /// The `db_uuid` the pack's header holds.
        found: [u8; 16],
    },
    /// `bind` names a chunk this pack handle has not staged with the manifest's length and CRC32C (a caller's error:
    /// binding it would publish a blob that cannot be read back). Nothing was written.
    #[error("chunk {index} of upload {upload_id} is not staged as the manifest describes it")]
    ChunkNotStaged {
        /// The upload.
        upload_id: UploadId,
        /// The chunk's index.
        index: u32,
    },
    // -- remote (9.3) --
    /// A storage operation of the remote layout failed (SPEC §9.4, §10.1). Corruption a backend reports is
    /// [`Error::Corrupt`] instead.
    #[error("blob storage failed")]
    Storage(#[source] persia_storage::Error),
    /// The backend has no conditional `put_if_absent`, so it cannot stage or bind blobs (SPEC §9.4: `Unsupported`).
    #[error("the storage backend has no conditional put, so it cannot store blobs: {reason}")]
    ConditionalPutUnsupported {
        /// Why, in the backend's words ([`persia_storage::Error::Unsupported`]).
        reason: std::borrow::Cow<'static, str>,
    },
    /// A resumed upload does not continue what was stored (SPEC §9.4): a [`Chunker`](crate::Chunker) resumed at chunk `k`
    /// needs a hasher fed exactly the `k` full chunks before it. A caller's error.
    #[error("invalid resume: {what}")]
    InvalidResume {
        /// What does not fit.
        what: &'static str,
    },
    //
    //

    // -- documents (9.4) --
    /// The id computed from a blob's bytes is not the `expected_id` the caller passed (SPEC §9.6, ADR-0034 item 5):
    /// a caller's error, not corruption. Nothing was bound.
    #[error("the blob's bytes hash to {actual}, not the expected {expected}")]
    BlobIdMismatch {
        /// The id the caller expected.
        expected: BlobId,
        /// The SHA-256 of the bytes read.
        actual: BlobId,
    },
    /// A `put_blob`'s `mime` or `user_meta` breaks a rule of SPEC §9.1 (a caller's error), found before any byte is
    /// read.
    #[error("the blob reference put_blob's mime and user_meta describe is invalid")]
    InvalidBlobRef(#[source] persia_format::EncodeError),
    /// A `put_blob`'s `bind_budget` is above the cap (a caller's error), found before any byte is read: GC's grace
    /// period must be at least twice this cap, since a `put_if_absent` started inside the budget can land after it
    /// (SPEC §9.4, §9.5).
    #[error("bind budget {budget:?} above the maximum {max:?}")]
    BindBudgetAboveMax {
        /// The budget asked for.
        budget: std::time::Duration,
        /// The cap.
        max: std::time::Duration,
    },
    //
    //

    // -- followups (9.2, 9.4) --
    /// Stored bytes of the blob pack break a rule of their encoding, found in the slot or frame that starts at `offset`
    /// (ROADMAP 9.2.8): the header page at 0, a superblock slot at 4096 or 8192, or a frame from 12288 on. Corruption
    /// like [`Error::Corrupt`] ([`Error::is_corruption`]); [`Error::corrupt_offset`] reads the offset.
    #[error("corrupt {encoding} in the slot or frame at offset {offset}: {what}")]
    CorruptAt {
        /// The encoding the bytes were read as, e.g. `"blob pack"` or `"blob manifest"` (in a `BlobIndex` frame).
        encoding: &'static str,
        /// What was wrong.
        what: &'static str,
        /// The absolute offset in the pack file of the slot or frame holding the bytes.
        offset: u64,
    },

    /// Another read-write handle, in this process or another, holds the pack's writer lock: one pack writer at a
    /// time (SPEC §9.3, ROADMAP 9.2.7, 9.2.15, ADR-0053). Nothing was opened or swept. Also returned for a moment
    /// while `Container::side_files` or `sweep_stale_files` probes that lock: retry the open then
    /// (`BlobDatabase::create` removes the container it made on this error, so a retry can create it again).
    #[error("the blob pack is locked by another writer")]
    PackLocked,
    //
    /// A `put_blob` failed once its upload had attempted a chunk write (it may have staged chunks), and a later
    /// `put_blob` can resume it with `token` (`PutBlobOptions::resume`; SPEC §9.4, ROADMAP 9.3.4, ADR-0053). Its pins
    /// were dropped with the error: the grace period keeps the upload resumable (SPEC §9.5). `source` is the failure.
    #[error("the upload was interrupted and can be resumed")]
    UploadInterrupted {
        /// What a later `put_blob` resumes with.
        token: crate::remote::ResumeToken,
        /// Why the upload stopped.
        #[source]
        source: Box<Error>,
    },
    /// This store cannot resume an upload: only the remote layout can (SPEC §9.3: local uploads are not resumable;
    /// ADR-0053). A caller's error.
    #[error("this blob store cannot resume an upload")]
    ResumeUnsupported,
    //
    // -- resume checks (9.3.7) --
    /// A resume (`PutBlobOptions::resume`) given neither an `expected_id` nor an `expected_size` (SPEC §9.4, §9.6;
    /// ROADMAP 9.3.7): a reader that ends where the kept run ends would bind that shorter blob unnoticed. A caller's
    /// error, found before any byte is read or written.
    #[error("a resume needs an expected id or an expected size")]
    ResumeUnchecked,
    /// The blob's bytes are not `expected_size` long (SPEC §9.6, ROADMAP 9.3.7): a caller's error, not corruption,
    /// found when the reader ends, or as soon as it yields one byte more. Nothing was bound.
    #[error("the blob is {actual} bytes long, not the expected {expected}")]
    BlobSizeMismatch {
        /// The size the caller expected.
        expected: u64,
        /// The bytes read: at most one past `expected` (a longer reader is not read further), or the kept run of a
        /// resume already longer than `expected`.
        actual: u64,
    },
    // -- reader leases (9.2.16) --
    /// Every attempt to take a reader lease was refused: its lock was not granted, or its new file was removed by a
    /// writer before the lock (SPEC §9.3, ADR-0054 item 4). Nothing is held; open again.
    #[error("could not take a reader lease after {attempts} attempts")]
    LeaseContended {
        /// How many attempts were made.
        attempts: u32,
    },
    /// Opening the container a reader lease belongs to failed (SPEC §9.3, ADR-0054 item 4): a file that is not a
    /// container, a damaged one, or an I/O error, classified as the container classifies it ([`Error::is_corruption`]).
    /// Also a failure of [`PackStore::committed_image`](crate::PackStore::committed_image) that is neither I/O nor
    /// corruption (an argument the image refused, a bug).
    #[error("a container operation of the pack failed")]
    Container(#[source] persia_storage::container::Error),
    // -- caller references (10.1.33) --
    /// A `BlobRef` the caller passes (to `put(doc, blob)` with a stored reference, to `get_blob` or `get_blob_range`;
    /// SPEC §9.6) names a blob this store has bound, but its size or chunk size is not the bound manifest's
    /// ([`BlobManifest::check_given_ref`](crate::BlobManifest::check_given_ref); ROADMAP 10.1.33): a caller's error,
    /// not corruption; a put logs nothing. The same mismatch in a reference read out of stored data (`verify`,
    /// [`BlobManifest::check_ref`](crate::BlobManifest::check_ref)) is [`Error::Corrupt`].
    #[error(
        "the blob reference to {blob_id} gives {field} {given}, but the stored blob's is {stored}"
    )]
    BlobRefMismatch {
        /// The blob the reference names.
        blob_id: BlobId,
        /// The first attribute that differs.
        field: BlobRefField,
        /// The reference's value of it.
        given: u64,
        /// The bound manifest's.
        stored: u64,
    },
}

/// An attribute of a `BlobRef` that its blob's manifest also records, checked against it ([`Error::BlobRefMismatch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlobRefField {
    /// The blob's length in bytes.
    Size,
    /// The chunk size the blob was stored with.
    ChunkSize,
}

impl core::fmt::Display for BlobRefField {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Size => "size",
            Self::ChunkSize => "chunk size",
        })
    }
}

impl Error {
    /// Whether the store refuses every write until it is reopened (the pack after a failed write or sync,
    /// [`Error::PackPoisoned`], SPEC §4.5), also when it is the source of an unknown outcome
    /// ([`Error::BindOutcomeUnknown`]): retrying on this handle cannot answer anything (ROADMAP 9.4.7).
    pub fn is_store_poisoned(&self) -> bool {
        match self {
            Self::PackPoisoned => true,
            Self::BindOutcomeUnknown(source) => source
                .downcast_ref::<Self>()
                .is_some_and(Self::is_store_poisoned),
            // ADR-0053: the wrapper only says the upload can be resumed; what failed is its source.
            Self::UploadInterrupted { source, .. } => source.is_store_poisoned(),
            _ => false,
        }
    }

    /// Whether stored bytes are corrupt, as opposed to a newer format or a caller's error.
    ///
    /// [`Error::UploadInterrupted`] is not corruption, even when its source is (SPEC §9.4): the upload can be resumed,
    /// and the source carries the cause. [`Error::corrupt_offset`] is `None` for the same reason.
    pub fn is_corruption(&self) -> bool {
        match self {
            Self::Corrupt { .. } | Self::CorruptAt { .. } => true,
            Self::Container(e) => e.is_corruption(),
            _ => false,
        }
    }

    /// The offset of the slot or frame a corruption was found in, when it is known ([`Error::CorruptAt`]).
    ///
    /// `None` for [`Error::UploadInterrupted`]: that error is a resumable upload, not a located corruption.
    pub const fn corrupt_offset(&self) -> Option<u64> {
        match self {
            Self::CorruptAt { offset, .. } => Some(*offset),
            _ => None,
        }
    }

    /// Whether this is an error after which a [`BlobStore::bind`](crate::BlobStore::bind) may have bound the
    /// manifest (SPEC §9.4): the caller binds again and never discards the upload.
    pub const fn is_bind_outcome_unknown(&self) -> bool {
        matches!(self, Self::BindOutcomeUnknown(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_pack_is_a_poisoned_store_also_behind_an_unknown_outcome() {
        assert!(Error::PackPoisoned.is_store_poisoned());
        assert!(Error::BindOutcomeUnknown(Box::new(Error::PackPoisoned)).is_store_poisoned());
        let nested = Error::BindOutcomeUnknown(Box::new(Error::BindOutcomeUnknown(Box::new(
            Error::PackPoisoned,
        ))));
        assert!(nested.is_store_poisoned());
        assert!(!Error::PackReadOnly.is_store_poisoned());
        let io = std::io::Error::other("timeout");
        assert!(!Error::BindOutcomeUnknown(Box::new(io)).is_store_poisoned());
    }

    #[test]
    fn an_interrupted_upload_is_resumable_not_corruption() {
        let wrap = |source: Error| Error::UploadInterrupted {
            token: crate::remote::ResumeToken {
                upload_id: UploadId::new(1),
                chunk_size: crate::ChunkSize::DEFAULT,
            },
            source: Box::new(source),
        };
        let corrupt = || Error::Corrupt {
            encoding: "blob chunk",
            what: "test",
        };
        // The source is corruption; the interrupt itself is not (SPEC §9.4: the upload can be resumed).
        assert!(corrupt().is_corruption());
        assert!(!wrap(corrupt()).is_corruption());
        assert!(!wrap(wrap(corrupt())).is_corruption());
        let at = Error::CorruptAt {
            encoding: "blob pack frame",
            offset: 42,
            what: "test",
        };
        assert_eq!(at.corrupt_offset(), Some(42));
        assert_eq!(wrap(at).corrupt_offset(), None);
        // A poisoned store behind the interrupt still has to be reopened: that helper does look through.
        assert!(wrap(Error::PackPoisoned).is_store_poisoned());
        let read = || Error::Read(std::io::Error::other("reader"));
        assert!(!wrap(read()).is_corruption());
        assert_eq!(wrap(read()).corrupt_offset(), None);
        assert!(!wrap(read()).is_store_poisoned());
        assert!(!wrap(corrupt()).is_bind_outcome_unknown());
    }

    /// ROADMAP 10.1.33: a caller's reference that does not match its blob is the caller's error, not damage.
    #[test]
    fn a_mismatched_caller_reference_is_not_corruption() {
        let e = Error::BlobRefMismatch {
            blob_id: BlobId::from_bytes([7; 32]),
            field: BlobRefField::ChunkSize,
            given: 65_537,
            stored: 65_536,
        };
        assert!(!e.is_corruption());
        assert!(!e.is_store_poisoned());
        assert_eq!(e.corrupt_offset(), None);
        assert_eq!(BlobRefField::Size.to_string(), "size");
        assert_eq!(BlobRefField::ChunkSize.to_string(), "chunk size");
    }
}
