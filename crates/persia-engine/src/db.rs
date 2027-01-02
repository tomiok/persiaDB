//! A database on a local container (SPEC §4, §8): the write path from `put` to a published commit.
//!
//! [`Database`] is the single writer (SPEC §8.4). An operation is checked by its collection's memtable, logged to
//! the WAL, and then made visible (SPEC §8.2.1 "What may be logged", ROADMAP 6.3.9). A commit flushes memtables into
//! `Segment` frames, appends the Manifest frame that lists them and writes the superblock slot (SPEC §4.5,
//! ROADMAP 6.3.1, 6.3.2), then publishes a new [`Snapshot`] to readers (ROADMAP 6.3.3). Commits happen on
//! [`Database::commit`], or when the [`CommitPolicy`] says so ([`Database::tick`], ROADMAP 6.3.4).
//!
//! Opening a database recovers the container, checks the committed manifest against the superblock (ROADMAP
//! 6.3.7), opens the segments through [`ContainerObjects`] (ROADMAP 6.3.6) and replays the WAL into fresh
//! memtables, flushing a memtable that fills up (SPEC §8.6, ROADMAP 6.6.1, 6.6.5). [`ReadOnlyDatabase`] opens a
//! database beside its writer and verifies it (ROADMAP 6.6.2, 6.6.3). Dropping a [`Database`] joins its merge
//! workers first (they do not hold the container file), then drops the container, which unlocks the writer lock
//! before closing it (SPEC §4.5.1, ROADMAP 6.6.11).
//!
//! ```
//! use persia_engine::db::{Database, DatabaseOptions};
//! use persia_engine::document::{Document, Value};
//! use persia_engine::schema::{FieldKind, SchemaBuilder, TextOptions};
//! use persia_engine::wal::Durability;
//! use persia_storage::container::sim::{CrashLoss, SimFile};
//!
//! let schema = SchemaBuilder::new("notes")
//!     .field("body", FieldKind::Text(TextOptions::default()))
//!     .build()?;
//! let body = schema.field("body").map(|f| f.id()).ok_or("no field")?;
//! let file = SimFile::new();
//! let mut db = Database::create_on(file.clone(), [7; 16], DatabaseOptions::default())?;
//! db.create_collection(schema)?;
//! db.put("notes", &Document::new("n1").with(body, Value::String("hello".into())), Durability::Fsync)?;
//! let reader = db.reader();
//! assert_eq!(reader.snapshot().collection("notes").map(|c| c.memtable().live_count()), Some(1));
//!
//! assert_eq!(db.commit()?, 3); // create, collection, flush
//! let notes = reader.snapshot();
//! let notes = notes.collection("notes").ok_or("no collection")?;
//! assert_eq!((notes.segments().len(), notes.memtable().live_count()), (1, 0));
//! drop(db);
//!
//! let db = Database::open_on(file.crash(CrashLoss::All), DatabaseOptions::default())?;
//! assert_eq!(db.snapshot().collection("notes").map(|c| c.segments()[0].doc_count()), Some(1));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod clock;
mod compact_only;
mod compaction;
mod exec;
mod flush;
mod merging;
mod objects;
mod obsolete;
mod parents;
mod policy;
mod read_only;
mod recovery;
mod relaxed;
mod search;
mod snapshot;
mod unicode_tables;
mod verify;
mod views;

// A copy of the committed state and the writing of a backup (ROADMAP 10.1.8, ADR-0067).
mod backup;

// -- gc (9.5) --
// The blob references GC marks (ROADMAP 9.5.1): `Database` methods in `blob_refs`; its `pub use` lines go here.
mod blob_refs;

mod commit_log;

// The writer of a database in an object store (ROADMAP 12.3.2).
mod remote_writer;

// The writer's open for the blob GC's mark only, with stand-in analyzers (ROADMAP 10.4.7, ADR-0069).
mod mark_only;

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Instant;

use arc_swap::ArcSwap;
use bytes::Bytes;
use persia_analysis::AnalyzerRegistry;
use persia_format::source::ByteSource;
use persia_storage::container::{self, Container, ContainerFile, Mode};
use roaring::RoaringBitmap;

pub use backup::{CommittedImage, write_backup, write_backup_in};
pub use clock::{Clock, ManualClock, SegmentIds, SystemClock};
use commit_log::CommitLog;
pub use compact_only::CompactOnlyDatabase;
pub use compaction::{Compacted, CompactionHold, CompactionOptions, CompactionStats};
pub use exec::{CancelToken, ExecTerms, Execution, PoolError, SearchPool, Threads};
pub use mark_only::MarkOnlyDatabase;
pub use merging::{MergeOutcome, MergeStats};
pub use objects::ContainerObjects;
use obsolete::Pin;
pub use obsolete::{ObsoleteKind, ObsoleteObject};
pub use parents::{create_parent_dirs, create_parent_dirs_in};
pub use policy::{CommitPolicy, CommitReason, MemtableState};
pub use read_only::{
    MappedReads, ReadOnlyDatabase, ReadOnlyOptions, Refreshed, RemoteDatabase, SkippedAnalysis,
};
pub use relaxed::{
    Correction, Relaxation, RelaxationStats, RelaxedHit, RelaxedQuery, RelaxedResults,
    RelaxedSearchError,
};
pub use remote_writer::{RemoteLog, RemoteOptions, RemoteWriter};
pub use search::{
    Cursor, CursorOrigin, DEFAULT_LIMIT, SearchHit, SearchRequest, SearchResults, StepCursor,
};
pub use snapshot::{CollectionSnapshot, DatabaseReader, Located, Snapshot};
pub use verify::{BlobRefSite, BlobReference, Tail, VerifyReport};
pub use views::{CollectionHit, CollectionViews};

use crate::document::Document;
use crate::lease::LeaseError;
use crate::manifest::{
    ApplyError, CollectionChange, CollectionDiff, LayoutError, Location, Manifest, ManifestDiff,
    ManifestEncodeError, ManifestError, SegmentEntry, SegmentId,
};
use crate::memtable::{Logged, Memtable, MemtableError};
use crate::merge::MergeOptions;
use crate::query::QueryCompiler;
use crate::schema::{CollectionSchema, EvolutionError, FieldKind};
use crate::segment::{
    BlockCache, CacheStats, ReadError, Segment, SegmentError, SegmentMeta, SegmentRanges,
    Tombstones, WriteOptions,
};
use crate::tombstone::{SidecarError, TombstoneSidecar};
use crate::view::{SearchView, SegmentView};
use crate::wal::{
    DEFAULT_CHUNK_TARGET, Durability, LogObjectError, RecordError, ReplayError, WalMark, WalRecord,
    WalWriteError, WalWriter,
};

/// Why a database operation failed.
#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    /// The container failed; after a failed write or sync the database is poisoned.
    #[error("container")]
    Container(#[from] container::Error),
    /// Reading a committed object failed ([`ContainerObjects`]).
    #[error(transparent)]
    Storage(#[from] persia_storage::Error),
    /// The committed manifest does not decode. Its message ends with the [`ManifestError`]'s, so `source()` does not
    /// return that error as well: a printer that joins the chain of causes (`anyhow`'s `{:#}`) would repeat it (the
    /// Rust API guideline: the cause goes in `Display` or in `source()`, not both; ROADMAP 10.5.52). Match the
    /// variant to reach it.
    #[error("manifest: {0}")]
    Manifest(ManifestError),
    /// The next manifest does not encode (it would exceed its size limit).
    #[error(transparent)]
    ManifestEncode(#[from] ManifestEncodeError),
    /// A commit does not apply to the current manifest: a bug, since the database plans every commit itself.
    #[error(transparent)]
    Apply(#[from] ApplyError),
    /// The committed manifest holds an object location (SPEC §8.7.1).
    #[error(transparent)]
    Layout(#[from] LayoutError),
    /// The committed manifest disagrees with the superblock slot that commits it (SPEC §8.7, ROADMAP 6.3.7).
    #[error("the manifest's {field} is {manifest}, the superblock's {superblock}")]
    SlotMismatch {
        /// `seq`, `fence_token` or `wal_start`.
        field: &'static str,
        /// The manifest's value.
        manifest: u64,
        /// The slot's value.
        superblock: u64,
    },
    /// A committed segment does not open, or is not the segment its manifest entry describes, or fails
    /// [`Segment::verify`] ([`ReadOnlyDatabase::verify`]).
    #[error("collection {collection:?}, segment {id}")]
    OpenSegment {
        /// The collection.
        collection: String,
        /// The segment.
        id: SegmentId,
        /// What was wrong.
        source: ReadError,
    },
    /// A committed segment's footer disagrees with its manifest entry (corruption).
    #[error(
        "collection {collection:?}, segment {id}: the footer's {field} disagrees with the manifest"
    )]
    SegmentMismatch {
        /// The collection.
        collection: String,
        /// The segment.
        id: SegmentId,
        /// `segment_id` or `doc_count`.
        field: &'static str,
    },
    /// Reading a committed segment failed while a commit was planned: nothing was written.
    #[error("collection {collection:?}, segment {id}")]
    ReadSegment {
        /// The collection.
        collection: String,
        /// The segment.
        id: SegmentId,
        /// What was wrong.
        source: ReadError,
    },
    /// A committed tombstone sidecar does not decode, or a planned one breaks a rule of SPEC §8.3 (a bug: nothing
    /// was written then).
    #[error("collection {collection:?}, segment {id}")]
    Sidecar {
        /// The collection.
        collection: String,
        /// The segment.
        id: SegmentId,
        /// What was wrong.
        source: SidecarError,
    },
    /// A committed tombstone sidecar disagrees with its manifest entry (corruption).
    #[error(
        "collection {collection:?}, segment {id}: the tombstone sidecar's {field} disagrees with the manifest"
    )]
    SidecarMismatch {
        /// The collection.
        collection: String,
        /// The segment.
        id: SegmentId,
        /// `segment_id`, `version`, `doc_count` or `deleted`.
        field: &'static str,
    },
    /// A document id is live in two committed segments ([`ReadOnlyDatabase::verify`]): a commit leaves at most one
    /// live copy of each id (SPEC §8.3), so this is corruption.
    #[error("collection {collection:?}: the id {id:?} is live in two segments")]
    LiveTwice {
        /// The collection.
        collection: String,
        /// The id.
        id: String,
    },
    /// The container holds corrupt bytes after its committed `log_end`, from `offset` on, which a read-only open
    /// read up to and a read-write open truncates or quarantines (SPEC §4.4; [`ReadOnlyDatabase::verify`]).
    #[error("the container is corrupt after its last commit, at offset {offset}")]
    CorruptTail {
        /// Where the scan from `log_end` stopped.
        offset: u64,
    },
    /// A committed schema names an analyzer that is not a built-in of this build and that the registry the database
    /// is opened with lacks ([`DatabaseOptions::registry`], SPEC §6.2.2): register it, or open with a build that has
    /// it. Not corruption: the open fails before any segment is read.
    #[error(
        "collection {collection:?}, field {field:?}: analyzer {analyzer} is not registered (not a built-in of this build; open with a registry that has it)"
    )]
    UnregisteredAnalyzer {
        /// The collection.
        collection: String,
        /// The field.
        field: String,
        /// The analyzer, `name@version`.
        analyzer: String,
    },
    /// An open that skips the analysis of a `text` field whose analyzer its registry lacks (a [`CompactOnlyDatabase`]
    /// or a [`MarkOnlyDatabase`], ADR-0068, ADR-0069) refuses a database whose WAL, from `wal_start` on, holds a
    /// *pending record* (as SPEC §8.6 defines it) of that field's collection: such records can only be indexed, and
    /// flushed, with the analyzer. Its pre-scan finds one before the replay (ROADMAP 10.4.8), so the
    /// refused open writes nothing but the container's tail repair: no segment, no segment id, no commit. Open the
    /// database with its application (a registry that has the analyzer) and close it (closing a `persia::Db` commits,
    /// which flushes every memtable; with the engine, commit), then retry. Not corruption. (The same error also guards
    /// any commit of such a handle that would flush such a collection, as defence in depth: none can happen.)
    #[error(
        "collection {collection:?} has writes in the WAL that only the analyzer {analyzer} of field {field:?} can index, and this open lacks it (it refuses before replaying them, writing nothing); open the database with its application and close it (closing a `persia::Db` commits them), then retry"
    )]
    AnalysisSkipped {
        /// The collection.
        collection: String,
        /// A field whose analysis is skipped.
        field: String,
        /// Its analyzer, `name@version`.
        analyzer: String,
    },
    /// [`ReadOnlyDatabase::refresh`] found another database in the container (another `db_uuid`: a file put at the
    /// path), or an older commit of this one (`found` below `current`), so it kept the state it had (ROADMAP 6.6.6,
    /// ADR-0060). An older commit is a restore, or, transiently, a power loss on the writer's host that dropped the
    /// superblock slot this reader read before the writer's `fdatasync` of it: the slot before it is found until the
    /// restarted writer's open retires the commit the lost slot named with one of its own (ROADMAP 6.6.9), and a
    /// refresh after that one succeeds. Not corruption; refresh again later, or open the reader again to follow a
    /// restored file.
    #[error(
        "refresh refused: the container holds {} (seq {found}; the reader shows seq {current})",
        if *other_database { "another database" } else { "an older commit" }
    )]
    RefreshRefused {
        /// Whether its `db_uuid` differs; otherwise its committed `seq` is older.
        other_database: bool,
        /// The `seq` the reader shows.
        current: u64,
        /// The committed `seq` found.
        found: u64,
    },
    /// An object store holds no manifest under `manifests/`: there is no database, or its first commit has not completed
    /// ([`RemoteDatabase::open`]).
    #[error("no database: the store holds no manifest")]
    NoDatabase,
    /// The newest manifest in an object store names an object the store lacks, and no newer manifest replaced it
    /// meanwhile (SPEC §10.4): corruption.
    #[error("the newest manifest (seq {seq}) needs an object the store lacks: {object}")]
    MissingObject {
        /// The manifest's `seq`.
        seq: u64,
        /// The object, as the failed read named it.
        object: String,
    },
    /// A manifest object holds another `seq` than its key says (corruption).
    #[error("the manifest at seq {key} says its seq is {manifest}")]
    ManifestKey {
        /// The `seq` in the key.
        key: u64,
        /// The `seq` in the manifest.
        manifest: u64,
    },
    /// [`RemoteDatabase::refresh`] found a newest manifest with a lower `seq` or fence token than the one shown, so it
    /// kept the state it had (SPEC §10.4 step 4). Another database or an older copy was put in the store.
    #[error(
        "refresh refused: the store's newest manifest went back from seq {current_seq} (fence token {current_token}) to seq {found_seq} (fence token {found_token})"
    )]
    WentBack {
        /// The `seq` shown.
        current_seq: u64,
        /// The fence token shown.
        current_token: u64,
        /// The `seq` found; 0 when the store holds no manifest.
        found_seq: u64,
        /// The fence token found.
        found_token: u64,
    },
    /// [`RemoteWriter::create`] found a manifest: the store holds a database.
    #[error("the store already holds a database")]
    DatabaseExists,
    /// The writer lease could not be taken, or was lost (SPEC §11.3). A writer that lost it writes no more: open again.
    #[error(transparent)]
    Lease(#[from] LeaseError),
    /// Another writer took over (SPEC §10.4): it made `object`, which this writer would have made, or which is newer
    /// than what this one committed. This writer writes no more.
    #[error("another writer took over this database: it wrote {object}")]
    Fenced {
        /// The object's key.
        object: String,
    },
    /// Whether the commit `seq` happened is unknown: the store did not answer within the writer's budget
    /// ([`RemoteOptions::commit_budget`]), or another writer took over meanwhile. Nothing was deleted, and the writer
    /// writes no more. The next open finds out.
    #[error("whether commit {seq} happened is unknown")]
    CommitUnknown {
        /// The commit's `seq`.
        seq: u64,
        /// Why.
        source: Box<DatabaseError>,
    },
    /// Whether the log object `object` was made is unknown, and with it whether the writes in it happened: the store did
    /// not answer within the writer's budget ([`RemoteOptions::commit_budget`]), or another writer took over meanwhile.
    /// The writer writes no more. The next open finds out.
    #[error("whether the writes in {object} happened is unknown")]
    WriteUnknown {
        /// The object's key.
        object: String,
        /// Why.
        source: Box<DatabaseError>,
    },
    /// An object of a remote log does not decode, or is not the one its key says (SPEC §10.4).
    #[error("{object}")]
    LogObject {
        /// The object's key.
        object: String,
        /// What was wrong.
        source: LogObjectError,
    },
    /// Building a segment failed: nothing was written.
    #[error(transparent)]
    Segment(#[from] SegmentError),
    /// The memtable rejected the operation; it was not logged.
    #[error(transparent)]
    Memtable(#[from] MemtableError),
    /// Document `index` of a batch was rejected; the documents before it are applied and logged with the batch's
    /// durability, the rest are not.
    #[error("document {index} of the batch")]
    BatchRejected {
        /// Its position in the batch.
        index: usize,
        /// Why.
        source: MemtableError,
    },
    /// The operation cannot be a WAL record; it was not logged.
    #[error(transparent)]
    Record(#[from] RecordError),
    /// Writing the WAL failed; the database is poisoned.
    #[error(transparent)]
    Wal(#[from] WalWriteError<container::Error>),
    /// Replaying the WAL failed: the open fails.
    #[error(transparent)]
    Replay(#[from] ReplayError),
    /// No committed collection has the name.
    #[error("no collection {name:?}")]
    NoSuchCollection {
        /// The name.
        name: String,
    },
    /// A collection of that name exists.
    #[error("collection {name:?} exists")]
    CollectionExists {
        /// The name.
        name: String,
    },
    /// A schema change that SPEC §6.2.4 forbids ([`Database::evolve_collection`]); nothing was written.
    #[error("collection {collection:?}")]
    Evolution {
        /// The collection.
        collection: String,
        /// Why.
        source: EvolutionError,
    },
    /// An invariant of the database did not hold: a bug, reported rather than acted on. Found while a commit is
    /// planned, nothing was written; found later, the database is poisoned.
    #[error("internal error: {what}")]
    Internal {
        /// What did not hold.
        what: &'static str,
    },
    /// A merge worker thread could not be started; nothing was merged.
    #[error("starting a merge thread")]
    MergeThread(#[source] std::io::Error),
    /// An operation failed (`error`), and so did the step that followed it to keep the database consistent
    /// (`later`, from doing `step`): a batch that ends early still reaches its durability for the documents before
    /// (SPEC §8.2.1). The message names `step` and `later` with its causes (`later` is no `source()`); `error` is the
    /// [`source`](std::error::Error::source) and [`Self::primary`], as `persia_storage` combines I/O errors. A failed
    /// `later` sync also poisons the database.
    #[error(
        "{step} then failed ({}), after the first error",
        crate::causes::Causes(&**later)
    )]
    ThenFailed {
        /// The first failure, the one the operation reports.
        #[source]
        error: Box<DatabaseError>,
        /// The step that followed it.
        step: &'static str,
        /// How that step failed.
        later: Box<DatabaseError>,
    },
    /// An earlier write, sync or commit failed, so what reached the disk is unknown: reopen the database.
    #[error("an earlier write failed; reopen the database to recover")]
    Poisoned,
}

/// What `#[from]` would generate, without the `source()` it implies ([`DatabaseError::Manifest`]).
impl From<ManifestError> for DatabaseError {
    fn from(error: ManifestError) -> Self {
        Self::Manifest(error)
    }
}

impl DatabaseError {
    /// The error an operation reports first: itself, or for [`Self::ThenFailed`] the first failure, not the one of
    /// the step that followed it. A `ThenFailed` from a failed sync has also poisoned the database: a caller that
    /// branches on the primary error alone gets [`DatabaseError::Poisoned`] from its next write.
    ///
    /// ```
    /// use persia_engine::db::DatabaseError;
    ///
    /// let both = DatabaseError::ThenFailed {
    ///     error: Box::new(DatabaseError::NoSuchCollection { name: "c".into() }),
    ///     step: "syncing the WAL",
    ///     later: Box::new(DatabaseError::Poisoned),
    /// };
    /// assert!(matches!(both.primary(), DatabaseError::NoSuchCollection { .. }));
    /// assert!(matches!(DatabaseError::Poisoned.primary(), DatabaseError::Poisoned));
    /// ```
    pub fn primary(&self) -> &DatabaseError {
        let mut error = self;
        while let Self::ThenFailed { error: first, .. } = error {
            error = first;
        }
        error
    }

    /// `error`, with the failure of the step that followed it (`later`, from doing `step`) added: it never replaces
    /// `error` ([`Self::ThenFailed`]).
    pub(crate) fn then_failed(error: Self, step: &'static str, later: Self) -> Self {
        Self::ThenFailed {
            error: Box::new(error),
            step,
            later: Box::new(later),
        }
    }

    /// Whether stored bytes are corrupt.
    pub fn is_corruption(&self) -> bool {
        match self {
            Self::Container(e) => e.is_corruption(),
            Self::Storage(e) => e.is_corruption(),
            Self::Manifest(e) => e.is_corruption(),
            Self::OpenSegment { source, .. } | Self::ReadSegment { source, .. } => {
                source.is_corruption()
            }
            Self::Sidecar { source, .. } => source.is_corruption(),
            Self::Replay(e) => e.is_corruption(),
            Self::LogObject { source, .. } => source.is_corruption(),
            Self::Layout(_)
            | Self::MissingObject { .. }
            | Self::Lease(LeaseError::Missing)
            | Self::ManifestKey { .. }
            | Self::SlotMismatch { .. }
            | Self::SegmentMismatch { .. }
            | Self::SidecarMismatch { .. }
            | Self::LiveTwice { .. }
            | Self::CorruptTail { .. } => true,
            Self::Lease(LeaseError::Record(e)) => e.is_corruption(),
            Self::ThenFailed { error, later, .. } => error.is_corruption() || later.is_corruption(),
            _ => false,
        }
    }

    /// Whether the call was refused because the container's file was moved, removed, replaced, cut or grown from outside
    /// (SPEC §4.5.3): nothing was written, nothing is poisoned, and the same call may succeed once the file is back.
    pub fn is_changed_outside(&self) -> bool {
        matches!(self, Self::Container(e) if e.is_changed_outside())
    }
}

/// How a [`Database`] is opened. No option is stored in the container.
#[derive(Debug)]
pub struct DatabaseOptions {
    /// When the database commits on its own.
    pub policy: CommitPolicy,
    /// The analyzers of `text` fields: the built-in ones, which the database always has whatever this holds, and
    /// those registered here (SPEC §6.2.2). An open fails with [`DatabaseError::UnregisteredAnalyzer`] if a schema
    /// names one this lacks.
    pub registry: AnalyzerRegistry,
    /// Where time is read.
    pub clock: Arc<dyn Clock>,
    /// Where new segment ids come from.
    pub segment_ids: SegmentIds,
    /// How segments are encoded.
    pub write_options: WriteOptions,
    /// The size at which the WAL writer closes a chunk (SPEC §8.2.1).
    pub wal_chunk_target: usize,
    /// How segments are merged in the background (SPEC §8.5).
    pub merge: MergeOptions,
    /// When the container is compacted on its own (SPEC §4.6).
    pub compaction: CompactionOptions,
    /// The cache of decoded blocks every segment this database opens reads through (SPEC §10.6, ROADMAP 10.2.5): the
    /// segments its open recovers, those its flushes and merges write, and those a schema change opens again. `None`
    /// (the default): each open makes a new cache of [`BlockCache::DEFAULT_CAPACITY`] (64 MiB) for that database
    /// alone, however many opens use options built alike. `Some`: that cache, shared by every database
    /// given the same `Arc`, under its one budget. [`Database::block_cache`] and [`Database::block_cache_stats`]
    /// read the one in use.
    pub block_cache: Option<Arc<BlockCache>>,
    /// Caps each memtable's docids, so tests reach the limit.
    #[cfg(test)]
    pub(crate) memtable_max_docs: Option<u32>,
}

impl Default for DatabaseOptions {
    fn default() -> Self {
        Self {
            policy: CommitPolicy::default(),
            registry: AnalyzerRegistry::builtin(),
            clock: Arc::new(SystemClock),
            segment_ids: SegmentIds::random(),
            write_options: WriteOptions::default(),
            wal_chunk_target: DEFAULT_CHUNK_TARGET,
            merge: MergeOptions::default(),
            compaction: CompactionOptions::default(),
            block_cache: None,
            #[cfg(test)]
            memtable_max_docs: None,
        }
    }
}

impl DatabaseOptions {
    /// These options with every built-in analyzer in the registry, as a database opens with them.
    fn with_builtins(mut self) -> Self {
        self.registry = std::mem::take(&mut self.registry).with_builtins();
        self
    }

    /// The cache an open with these options reads through (SPEC §10.6): the one given, else a new one of
    /// [`BlockCache::DEFAULT_CAPACITY`] for that database alone.
    fn cache(&self) -> Arc<BlockCache> {
        self.block_cache
            .clone()
            .unwrap_or_else(|| Arc::new(BlockCache::default()))
    }
}

/// Fails with [`DatabaseError::UnregisteredAnalyzer`] if `registry` lacks an analyzer of a `text` field of `schema`,
/// collection `collection` (SPEC §6.2.2).
pub(crate) fn check_analyzers(
    collection: &str,
    schema: &CollectionSchema,
    registry: &AnalyzerRegistry,
) -> Result<(), DatabaseError> {
    for field in schema.fields() {
        if let FieldKind::Text(options) = field.kind()
            && registry
                .get(options.analyzer.name(), options.analyzer.version())
                .is_none()
        {
            return Err(DatabaseError::UnregisteredAnalyzer {
                collection: collection.to_owned(),
                field: field.name().to_owned(),
                analyzer: options.analyzer.to_string(),
            });
        }
    }
    Ok(())
}

/// A committed segment and its current deletions (SPEC §8.3).
#[derive(Debug, Clone)]
struct LiveSegment {
    segment: Arc<Segment>,
    /// Its current tombstone sidecar's version and deleted docids; `None` while it has none.
    deleted: Option<(u64, Arc<Tombstones>)>,
    /// The instances opened with the collection's earlier schemas, which older snapshots may still hold (ROADMAP
    /// 6.3.10): an obsolete segment stays referenced while any of them is.
    earlier: Vec<Weak<Segment>>,
}

impl LiveSegment {
    fn new(segment: Arc<Segment>, deleted: Option<(u64, Arc<Tombstones>)>) -> Self {
        Self {
            segment,
            deleted,
            earlier: Vec::new(),
        }
    }

    /// What readers may hold of the segment, for [`ObsoleteObject`] tracking.
    fn pin(&self) -> Pin {
        Pin::segment(&self.segment, &self.earlier)
    }

    /// Replaces the segment with `reopened`, the same bytes opened with the collection's evolved schema.
    fn reopened(&mut self, reopened: Arc<Segment>) {
        // Same reachability check as `Pin::referenced`: `upgrade` takes an `Acquire` and holds a strong
        // reference for the check. `Weak::strong_count` is a relaxed load, and the standard library says not
        // to use it to decide whether a snapshot still holds the segment.
        self.earlier.retain(|w| w.upgrade().is_some());
        let old = std::mem::replace(&mut self.segment, reopened);
        self.earlier.push(Arc::downgrade(&old));
    }

    /// The segment without its deleted documents.
    fn view(&self) -> SegmentView<'_> {
        SegmentView::new(&self.segment, self.deleted.as_ref().map(|(_, t)| &**t))
    }
}

/// The writer's state of one committed collection.
#[derive(Debug)]
struct Collection {
    schema: Arc<CollectionSchema>,
    segments: Vec<LiveSegment>,
    memtable: Memtable,
    /// When the memtable's oldest unflushed operation was applied; `None` while it is empty.
    first_write: Option<Instant>,
    /// When the memtable was last written; `None` while it is empty.
    last_write: Option<Instant>,
    /// Its relaxed searches since the open (ROADMAP 8.3.3), which every snapshot of it counts into.
    relaxation: Arc<relaxed::RelaxationCounters>,
    /// Compiles a request's `q` with the analyzers the memtable indexes with (SPEC §7.1.1, ROADMAP 10.1.10): one per
    /// schema, shared by the collection's snapshots, so its synonym maps and alternatives are built once.
    compiler: Arc<QueryCompiler>,
}

impl Collection {
    /// A collection of `schema` with `segments` and the empty `memtable`, whose analyzers its compiler takes; its
    /// counters start at zero.
    fn new(schema: Arc<CollectionSchema>, segments: Vec<LiveSegment>, memtable: Memtable) -> Self {
        Self {
            compiler: Arc::new(memtable.query_compiler()),
            schema,
            segments,
            memtable,
            first_write: None,
            last_write: None,
            relaxation: Arc::default(),
        }
    }
}

/// A memtable flush planned before anything is written.
#[derive(Debug)]
struct Planned {
    collection: String,
    /// Where the memtable stopped taking writes.
    mark: WalMark,
    /// Its segment, unless it has no live document.
    segment: Option<(SegmentId, flush::Flushed)>,
    /// The next tombstone sidecar of each committed segment it deletes from (SPEC §8.3).
    sidecars: Vec<PlannedSidecar>,
    /// The committed segments it deletes the last live documents of: removed instead (ROADMAP 6.4.6).
    emptied: Vec<Emptied>,
    /// The empty memtable that replaces it once the commit is durable.
    memtable: Memtable,
}

/// What a commit does to the set of collections or their schemas, applied to the writer's state once it is durable.
#[derive(Debug)]
enum Structural {
    None,
    /// A new collection, with its empty memtable.
    Create(String, Collection),
    /// A collection's evolved schema, its segments opened again with it (in segment order), and its empty memtable.
    Evolve {
        name: String,
        schema: Arc<CollectionSchema>,
        segments: Vec<Arc<Segment>>,
        memtable: Memtable,
    },
    Drop(String),
}

/// A committed segment a flush deletes the last live documents of, which its commit removes (SPEC §8.3, ROADMAP 6.4.6).
#[derive(Debug)]
struct Emptied {
    /// The segment's index in its collection's segments.
    index: usize,
    id: SegmentId,
    /// The sidecar version it was read at (0 for none), which the diff names.
    version: u64,
}

/// The next tombstone sidecar of a committed segment, encoded before anything is written.
#[derive(Debug)]
struct PlannedSidecar {
    /// The segment's index in its collection's segments.
    index: usize,
    sidecar: TombstoneSidecar,
    bytes: Bytes,
}

/// The single writer of a database on a local container (see the module docs).
pub type Database<F = File> = DatabaseWriter<Container<F>>;

/// The single writer of a database whose commits go to `L`: a container ([`Database`]) or an object store
/// ([`RemoteWriter`]).
#[derive(Debug)]
pub struct DatabaseWriter<L> {
    /// Dropped first (fields drop in declaration order): cancel and join merge workers while the
    /// segments they read and the container are still alive (SPEC §8.5).
    merges: merging::Merges,
    wal: WalWriter<L>,
    manifest: Arc<Manifest>,
    collections: BTreeMap<String, Collection>,
    published: Arc<ArcSwap<Snapshot>>,
    /// The snapshots a later commit replaced, which readers may still hold: GC's mark reads the live ones (SPEC §9.5,
    /// [`Database::referenced_blobs`]). Dead ones are dropped at each publish.
    retired: Vec<blob_refs::RetiredView>,
    options: DatabaseOptions,
    /// The cache every segment this database opens reads through: its options' or, by default, its own (SPEC §10.6).
    block_cache: Arc<BlockCache>,
    poisoned: bool,
    /// While an open replays the WAL, the position of the chunk it is in: a commit then keeps `wal_start` there, since
    /// the records from there on may not be in a memtable yet (ROADMAP 6.6.5).
    replaying: Option<u64>,
    /// What became of the compactions since the open.
    compactions: CompactionStats,
    /// How many [`CompactionHold`]s live: while any does, no automatic compaction runs (a backup copies the file).
    compaction_holds: Arc<std::sync::atomic::AtomicUsize>,
    /// What the relaxed searches of the collections dropped since the open counted (ROADMAP 8.3.3), so that
    /// [`Database::relaxation_stats`] never goes down.
    relaxation_dropped: RelaxationStats,
    /// The `text` fields whose analysis a [`CompactOnlyDatabase`]'s or [`MarkOnlyDatabase`]'s open skips (ADR-0068,
    /// ADR-0069): their collections' memtables stay empty (the open's pre-scan refuses a WAL with a record for them,
    /// ROADMAP 10.4.8) and are never flushed ([`Database::plan_flushes`], a backstop). Empty for every other open.
    skipped: Vec<SkippedAnalysis>,
}

impl Database<File> {
    /// Creates a database in a new container file at `path` (SPEC §4.5.1), which must not exist.
    ///
    /// # Errors
    /// As [`Container::create`] and [`Database::create_on`].
    pub fn create(path: impl AsRef<Path>, options: DatabaseOptions) -> Result<Self, DatabaseError> {
        Self::created(Container::create(path)?, options)
    }

    /// Opens the database in the container file at `path`, read-write.
    ///
    /// # Errors
    /// As [`Container::open`] and [`Database::open_on`].
    pub fn open(path: impl AsRef<Path>, options: DatabaseOptions) -> Result<Self, DatabaseError> {
        Self::recover(Container::open(path, Mode::ReadWrite)?, options)
    }
}

impl<F: ContainerFile + Sync + 'static> Database<F> {
    /// Creates a database in `file`, which must be empty, with id `db_uuid`, and commits its first, empty manifest
    /// (`seq` 1).
    ///
    /// # Errors
    /// [`DatabaseError::Container`] if the container cannot be created, or the first commit fails.
    pub fn create_on(
        file: F,
        db_uuid: [u8; 16],
        options: DatabaseOptions,
    ) -> Result<Self, DatabaseError> {
        Self::created(Container::create_on(file, db_uuid)?, options)
    }

    /// Opens the database in `file`, read-write (SPEC §8.6): recovers the container, reads the committed manifest
    /// and checks it against the superblock (ROADMAP 6.3.7), opens every segment, and replays the WAL.
    ///
    /// # Errors
    /// A corruption ([`DatabaseError::is_corruption`]) for a manifest, segment or WAL record that breaks the
    /// format, or disagrees with the superblock; [`DatabaseError::Container`] for an unusable container;
    /// [`DatabaseError::Replay`] for a record replay cannot apply.
    pub fn open_on(file: F, options: DatabaseOptions) -> Result<Self, DatabaseError> {
        Self::recover(Container::open_on(file, Mode::ReadWrite)?, options)
    }

    /// [`Database::open_on`] for a container the caller opened read-write and recovered, e.g. with
    /// [`Repair::Quarantine`](persia_storage::container::Repair::Quarantine) for a corrupt tail (ADR-0014), or with
    /// mapped reads enabled (SPEC §4.7).
    ///
    /// # Errors
    /// [`DatabaseError::Container`] with [`container::Error::ReadOnly`] for a container opened read-only; otherwise
    /// as [`Database::open_on`].
    pub fn open_container(
        container: Container<F>,
        options: DatabaseOptions,
    ) -> Result<Self, DatabaseError> {
        if container.mode() != Mode::ReadWrite {
            return Err(container::Error::ReadOnly {
                reason: container::ReadOnlyReason::OpenedReadOnly,
            }
            .into());
        }
        Self::recover(container, options)
    }

    /// [`Database::create_on`] for a container the caller just created, e.g. at a path of its own
    /// [`Vfs`](persia_storage::vfs::Vfs) ([`Container::create_in`]), which [`Database::compact`] needs.
    ///
    /// # Errors
    /// [`DatabaseError::Container`] with [`container::Error::InvalidInput`] for a container that holds a commit or a
    /// frame, or with [`container::Error::ReadOnly`] for one opened read-only; a failed first commit.
    pub fn create_container(
        container: Container<F>,
        options: DatabaseOptions,
    ) -> Result<Self, DatabaseError> {
        if container.mode() != Mode::ReadWrite {
            return Err(container::Error::ReadOnly {
                reason: container::ReadOnlyReason::OpenedReadOnly,
            }
            .into());
        }
        if container.superblock().seq != 0 || !container.frames().is_empty() {
            return Err(container::Error::InvalidInput(
                "a database is created in a new container".into(),
            )
            .into());
        }
        Self::created(container, options)
    }

    fn created(container: Container<F>, options: DatabaseOptions) -> Result<Self, DatabaseError> {
        unicode_tables::report_once();
        let options = options.with_builtins();
        let wal = WalWriter::resume(container, BTreeMap::new())
            .with_chunk_target(options.wal_chunk_target);
        let block_cache = options.cache();
        let mut db = Self::assemble(
            wal,
            Manifest::empty(),
            BTreeMap::new(),
            options,
            block_cache,
        );
        db.commit_guarded(Vec::new(), ManifestDiff::default(), Structural::None)?;
        Ok(db)
    }
}

impl<L: CommitLog> DatabaseWriter<L> {
    fn assemble(
        wal: WalWriter<L>,
        manifest: Manifest,
        collections: BTreeMap<String, Collection>,
        options: DatabaseOptions,
        block_cache: Arc<BlockCache>,
    ) -> Self {
        let manifest = Arc::new(manifest);
        let snapshot = snapshot_of(&manifest, &collections);
        Self {
            wal,
            manifest,
            collections,
            published: Arc::new(ArcSwap::from_pointee(snapshot)),
            retired: Vec::new(),
            merges: merging::Merges::new(options.merge.threads),
            options,
            block_cache,
            poisoned: false,
            replaying: None,
            compactions: CompactionStats::default(),
            compaction_holds: Arc::default(),
            relaxation_dropped: RelaxationStats::default(),
            skipped: Vec::new(),
        }
    }

    /// The committed manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The `seq` of the last commit.
    pub fn seq(&self) -> u64 {
        self.manifest.seq()
    }

    /// The `text` fields whose analysis this open skips: none but for a [`CompactOnlyDatabase`] or a
    /// [`MarkOnlyDatabase`] (ADR-0068, ADR-0069).
    pub(crate) fn skipped_analysis(&self) -> &[SkippedAnalysis] {
        &self.skipped
    }
}

impl<F: ContainerFile + Sync + 'static> Database<F> {
    /// The proof that this database holds its container's writer lock, with which its blob pack opens read-write
    /// (SPEC §9.3, ROADMAP 9.2.7, ADR-0053). It borrows the database.
    ///
    /// # Panics
    /// Never: a `Database` holds its container read-write from its open to its drop (see the comment inside).
    #[allow(clippy::expect_used)] // An invariant, not external data: see the comment.
    pub fn writer_proof(&self) -> container::WriterProof<'_> {
        // Every constructor checks the container is read-write (`open_container`, `create_container`, and the
        // `Mode::ReadWrite` opens), the container is never handed out mutably (a compaction moves the same handle to
        // the file it wrote), and a handle's mode never changes: a `Database` is always its container's writer.
        self.wal
            .log()
            .writer_proof()
            .expect("a Database holds its container read-write")
    }

    /// The container (read-only).
    pub fn container(&self) -> &Container<F> {
        self.wal.log()
    }
}

impl<L: CommitLog> DatabaseWriter<L> {
    /// The mark of the last operation logged to the WAL since this database was opened. Taken right after a
    /// [`Database::put`] or [`Database::delete`] returns `Ok`, it is that operation's: the operation is durable once
    /// [`Database::durable_mark`] reaches it.
    pub fn wal_mark(&self) -> WalMark {
        self.wal.mark()
    }

    /// The mark of the last operation known durable (SPEC §8.2.1): logged at [`Durability::Fsync`], or made durable
    /// by a later `Fsync` operation or a commit, which syncs the WAL first (SPEC §4.5 step 1). What holds something
    /// until the operation that needs it is durable compares with it, as the blob pin set does (SPEC §9.5). An
    /// operation logged `Buffered` or `Async` stays above it until then; of a [`RemoteWriter`], an `Async` one only until
    /// the store has answered its upload. It never goes down.
    pub fn durable_mark(&self) -> WalMark {
        self.wal.durable_mark()
    }

    /// The latest published snapshot.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.published.load_full()
    }

    /// What the relaxed searches of every collection did since the database was opened (SPEC §7.6, §12.4; ROADMAP
    /// 8.3.3): each collection's [`CollectionSnapshot::relaxation_stats`] added up, with what the collections dropped
    /// since counted, so no count goes down. A reader that searched a snapshot counts into its collection here.
    /// What a dropped collection counted is kept as of its drop: a search made after it on a snapshot taken before
    /// (which still holds the collection) counts in that snapshot's [`CollectionSnapshot::relaxation_stats`], not here.
    pub fn relaxation_stats(&self) -> RelaxationStats {
        self.collections
            .values()
            .fold(self.relaxation_dropped, |sum, c| {
                sum.plus(&c.relaxation.load())
            })
    }

    /// The cache every segment of this database reads its blocks through ([`DatabaseOptions::block_cache`], SPEC
    /// §10.6): this database's own unless its options were given one shared with others.
    pub fn block_cache(&self) -> &Arc<BlockCache> {
        &self.block_cache
    }

    /// The counters of [`Self::block_cache`], read now: reads served from it, reads that decoded their block, and the
    /// entries and decoded bytes it holds. With a cache shared by several databases, they are the cache's, not this
    /// database's share.
    ///
    /// ```
    /// use persia_engine::db::{Database, DatabaseOptions};
    /// use persia_engine::segment::BlockCache;
    /// use persia_storage::container::sim::SimFile;
    ///
    /// let db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
    /// assert_eq!(db.block_cache().capacity(), BlockCache::DEFAULT_CAPACITY);
    /// assert_eq!(db.block_cache_stats().misses, 0);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn block_cache_stats(&self) -> CacheStats {
        self.block_cache.stats()
    }

    /// A handle that loads the latest published snapshot from any thread.
    pub fn reader(&self) -> DatabaseReader {
        DatabaseReader {
            current: Arc::clone(&self.published),
        }
    }
}

impl<F: ContainerFile + Sync + 'static> Database<F> {
    /// The committed objects of the container, as [`Storage`](persia_storage::Storage) (ROADMAP 6.3.6).
    pub fn objects(&self) -> ContainerObjects<'_, F> {
        ContainerObjects::new(self.wal.log(), &self.manifest)
    }

    /// How much of the container file is live and how much a compaction would reclaim (SPEC §4.6). Live are the
    /// segment and sidecar frames the committed manifest lists, the obsolete ones a reader may still read
    /// ([`Database::obsolete`]), and everything from `wal_start` on; the rest (replaced segments, superseded
    /// sidecars, old manifests, consumed WAL chunks) is dead, until [`Database::compact`] reclaims it (on its own
    /// when due, [`CompactionOptions`]).
    ///
    /// ```
    /// use persia_engine::db::{Database, DatabaseOptions};
    /// use persia_engine::document::Document;
    /// use persia_engine::schema::{FieldKind, SchemaBuilder};
    /// use persia_engine::wal::Durability;
    /// use persia_storage::container::sim::SimFile;
    ///
    /// let schema = SchemaBuilder::new("items").field("n", FieldKind::I64 { stored: true }).build()?;
    /// let mut db = Database::create_on(SimFile::new(), [7; 16], DatabaseOptions::default())?;
    /// db.create_collection(schema)?;
    /// db.put("items", &Document::new("a"), Durability::Fsync)?;
    /// db.commit()?;
    /// let before = db.space_usage()?;
    /// db.put("items", &Document::new("a"), Durability::Fsync)?; // replaces "a"
    /// db.commit()?;
    /// // The consumed WAL chunks and the old manifest are dead now.
    /// assert!(db.space_usage()?.dead() > before.dead());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`DatabaseError::Container`] if a listed frame lies outside the file's frames or overlaps another (a manifest
    /// the open checks would have refused).
    pub fn space_usage(&self) -> Result<container::SpaceUsage, DatabaseError> {
        Ok(self.wal.log().space_usage(&self.live_below_wal())?)
    }

    /// Refuses a write that would go to a file moved, removed, replaced, cut or grown from outside (SPEC §4.5.3).
    /// Asked before anything of a write is logged or planned, so a refusal changes nothing and poisons nothing.
    /// The writes of this type ask it themselves; a caller asks it before it creates a file beside the database's, such
    /// as the first blob's pack.
    ///
    /// # Errors
    /// [`DatabaseError::Container`] with [`container::Error::Moved`] or [`container::Error::LengthChanged`].
    pub fn check_file(&self) -> Result<(), DatabaseError> {
        self.wal.log().check()
    }
}

impl<L: CommitLog> DatabaseWriter<L> {
    /// A memtable is held only while a [`Database::put_batch`] runs, and `&mut self` keeps every other write out
    /// meanwhile; one still held here was left by a batch that unwound (a panic). Its documents may not be durable,
    /// so they are never released: the database is poisoned instead, and a reopen decides what survived. Otherwise a
    /// later write would apply, durable but unseen, behind the stale hold.
    fn check_unheld(&mut self, collection: &str) -> Result<(), DatabaseError> {
        if self
            .collections
            .get(collection)
            .is_some_and(|c| c.memtable.is_held())
        {
            self.poisoned = true;
            return Err(DatabaseError::Poisoned);
        }
        Ok(())
    }

    /// [`Self::check_unheld`] for every collection, before an operation that flushes or publishes them all
    /// ([`Database::commit`], [`Database::tick`], a schema change or a drop): a stale hold may cover documents
    /// that are not durable, and a flush would publish them.
    fn check_none_held(&mut self) -> Result<(), DatabaseError> {
        if self.collections.values().any(|c| c.memtable.is_held()) {
            self.poisoned = true;
            return Err(DatabaseError::Poisoned);
        }
        Ok(())
    }

    /// Whether the database stopped writing until it is opened again (SPEC §4.5, §8.2): a failed write, sync or commit,
    /// or a batch that unwound. Every write from then on fails with [`DatabaseError::Poisoned`].
    ///
    /// ```
    /// # use persia_engine::db::{Database, DatabaseOptions};
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let db = Database::create(dir.path().join("app.persia"), DatabaseOptions::default())?;
    /// assert!(!db.is_poisoned());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn is_poisoned(&self) -> bool {
        // The container's own state too: a merge or a compaction that failed on it reports through its error first.
        self.poisoned || self.wal.log().is_poisoned()
    }

    fn usable(&self) -> Result<(), DatabaseError> {
        if self.poisoned {
            Err(DatabaseError::Poisoned)
        } else {
            self.wal.log().usable()
        }
    }

    /// Creates the collection `schema` describes, committing it at once: a record of a collection is logged only
    /// once its create is committed (SPEC §8.2.1). Returns the commit's `seq`.
    ///
    /// # Errors
    /// [`DatabaseError::CollectionExists`]; [`DatabaseError::Memtable`] if the registry lacks one of its analyzers;
    /// a failed commit (which poisons the database).
    pub fn create_collection(&mut self, schema: CollectionSchema) -> Result<u64, DatabaseError> {
        self.usable()?;
        let name = schema.name().to_owned();
        if self.collections.contains_key(&name) {
            return Err(DatabaseError::CollectionExists { name });
        }
        self.wal.log().check()?;
        let memtable = new_memtable(&schema, &self.options)?;
        let mut diff = ManifestDiff::default();
        let create = CollectionDiff::Create {
            schema: schema.clone(),
            segments: Vec::new(),
        };
        diff.collections.insert(name.clone(), create);
        let collection = Collection::new(Arc::new(schema), Vec::new(), memtable);
        self.commit_guarded(Vec::new(), diff, Structural::Create(name, collection))
    }

    /// Adds or replaces the document `doc` of `collection` (SPEC §8.1), with `durability` (SPEC §8.2.1). A memtable
    /// at its size threshold is flushed and committed first.
    ///
    /// The new version hides the earlier ones at once; the next commit tombstones the committed one (SPEC §8.3).
    ///
    /// # Errors
    /// [`DatabaseError::NoSuchCollection`], [`DatabaseError::Memtable`] or [`DatabaseError::Record`] for an operation
    /// that is rejected (and not logged), [`DatabaseError::Wal`] (which poisons the database), or a failed commit.
    /// An `Fsync` write, or one that finds its memtable full, is refused with [`DatabaseError::Container`] of
    /// [`container::Error::Moved`] or [`container::Error::LengthChanged`] if the file was changed from outside (SPEC
    /// §4.5.3): nothing is written or poisoned.
    ///
    /// When reaching `durability` for the writes before a rejected one also fails, the rejection is
    /// [`DatabaseError::ThenFailed`]'s [`primary`](DatabaseError::primary) and the failed sync is added to it.
    ///
    /// A [`RemoteWriter`] refuses every write with [`DatabaseError::Lease`] once its lease is lost. Its log fails with
    /// [`DatabaseError::Fenced`], [`DatabaseError::WriteUnknown`], or a `Lease` found just before the upload, each of
    /// which poisons the database. They speak of one object of the log. What went out in an object before it, `Buffered`
    /// writes and the first documents of a large batch, is durable, and the next open has it. The failure of an earlier
    /// `Async` write is the next call's.
    pub fn put(
        &mut self,
        collection: &str,
        doc: &Document,
        durability: Durability,
    ) -> Result<(), DatabaseError> {
        fn single(e: DatabaseError) -> DatabaseError {
            match e {
                DatabaseError::BatchRejected { source, .. } => DatabaseError::Memtable(source),
                DatabaseError::ThenFailed { error, step, later } => DatabaseError::ThenFailed {
                    error: Box::new(single(*error)),
                    step,
                    later,
                },
                other => other,
            }
        }
        self.put_batch(collection, std::slice::from_ref(doc), durability)
            .map_err(single)
    }

    /// [`Database::put`] of every document of `docs` in order, reaching `durability` once for all of them (one
    /// sync for `Fsync`, SPEC §8.2.1). The documents before the last are logged `Buffered` and the last one with
    /// `durability`; a batch of two or more holds the collection's memtable meanwhile, so a reader sees none of the
    /// batch until it is durable at `durability` (ROADMAP 6.3.12). The size threshold is checked before each
    /// document, so a batch may commit part of itself; that commit syncs the WAL first, so it publishes only durable
    /// documents. A failed sync poisons the database with the batch still unseen, and a reopen decides what survived.
    ///
    /// # Errors
    /// As [`Database::put`]; a rejected document is [`DatabaseError::BatchRejected`], after the documents before it
    /// are made durable (and then visible). If making them durable fails too, the rejection is the
    /// [`primary`](DatabaseError::primary) of a [`DatabaseError::ThenFailed`] that adds that failure. A flush inside the
    /// batch that is refused because the file was changed from outside (SPEC §4.5.3), or the writer's lease was lost (SPEC
    /// §11.3), ends it, and the documents before stay as `Buffered` ones do: visible, not written.
    pub fn put_batch(
        &mut self,
        collection: &str,
        docs: &[Document],
        durability: Durability,
    ) -> Result<(), DatabaseError> {
        self.usable()?;
        if !self.collections.contains_key(collection) {
            return Err(no_such(collection));
        }
        self.check_unheld(collection)?;
        if !docs.is_empty() {
            self.wal.log().check_write(durability)?;
        }
        // A single put is logged at `durability` before it is published: nothing to hold.
        let hold = docs.len() > 1;
        let result = self.put_each(collection, docs, durability, hold);
        // Released only once the batch reached `durability`: a poisoned database keeps it unseen.
        if hold
            && !self.poisoned
            && let Some(c) = self.collections.get(collection)
        {
            c.memtable.release();
        }
        result
    }

    /// The loop of [`Database::put_batch`]. On an error it reaches `durability` for the documents before (unless the
    /// WAL failed), so the caller may release the hold ([`Self::ended`]).
    fn put_each(
        &mut self,
        collection: &str,
        docs: &[Document],
        durability: Durability,
        hold: bool,
    ) -> Result<(), DatabaseError> {
        let last = docs.len().saturating_sub(1);
        for (index, doc) in docs.iter().enumerate() {
            let level = if index == last {
                durability
            } else {
                Durability::Buffered
            };
            let before = self
                .collections
                .get(collection)
                .map(|c| c.memtable.reader());
            if let Err(e) = self.flush_if_full(collection) {
                return Err(self.ended(durability, e));
            }
            let Self {
                wal, collections, ..
            } = &mut *self;
            let state = collections
                .get_mut(collection)
                .ok_or_else(|| no_such(collection))?;
            if hold {
                // A flush commit synced the WAL and published the flushed memtable's documents in a segment: its
                // hold is over. The new memtable holds the rest of the batch.
                let flushed = before.filter(|old| !old.reads(&state.memtable));
                if let Some(old) = &flushed {
                    old.release();
                }
                if index == 0 || flushed.is_some() {
                    state.memtable.hold();
                }
            }
            let logged = state.memtable.put_logged(doc, |encoded| {
                let record = WalRecord::put(collection, encoded)?;
                wal.append(&record, level).map_err(L::wal_error)
            });
            match self.written(collection, logged.map(drop)) {
                Ok(()) => {}
                Err(DatabaseError::Memtable(source)) => {
                    let rejected = DatabaseError::BatchRejected { index, source };
                    return Err(self.ended(durability, rejected));
                }
                Err(e) => return Err(self.ended(durability, e)),
            }
        }
        Ok(())
    }

    /// `error`, the failure that ends a batch, once the documents before it reached `durability` (SPEC §8.2.1):
    /// unless the WAL failed (the database is poisoned, and nothing is durable). A failure to reach it poisons the
    /// database ([`Self::reach`]) and is added to `error`, never replaces it ([`DatabaseError::ThenFailed`]).
    fn ended(&mut self, durability: Durability, error: DatabaseError) -> DatabaseError {
        // A flush refused because the file was changed from outside, or the lease lost: nothing is written there (SPEC
        // §4.5.3, §11.3), so the documents before stay buffered.
        if self.poisoned || error.is_changed_outside() || matches!(error, DatabaseError::Lease(_)) {
            return error;
        }
        match self.reach(durability) {
            Ok(()) => error,
            Err(later) => {
                DatabaseError::then_failed(error, "reaching the batch's durability", later)
            }
        }
    }

    /// Deletes the document with id `id` from `collection` (SPEC §8.1), with `durability`. The delete hides every
    /// version of the id at once; the next commit tombstones the committed ones (SPEC §8.3). Deleting an id the
    /// collection does not have is not an error.
    ///
    /// # Errors
    /// As [`Database::put`].
    pub fn delete(
        &mut self,
        collection: &str,
        id: &str,
        durability: Durability,
    ) -> Result<(), DatabaseError> {
        self.usable()?;
        self.check_unheld(collection)?;
        if self.collections.contains_key(collection) {
            self.wal.log().check_write(durability)?;
        }
        self.flush_if_full(collection)?;
        let Self {
            wal, collections, ..
        } = &mut *self;
        let state = collections
            .get_mut(collection)
            .ok_or_else(|| no_such(collection))?;
        let logged = state.memtable.delete_logged(id, || {
            let record = WalRecord::delete(collection, id)?;
            wal.append(&record, durability).map_err(L::wal_error)
        });
        self.written(collection, logged.map(drop))
    }

    /// Records the outcome of a logged operation on `collection`: its write times when it applied, poisoning when the
    /// WAL failed. A rejection becomes [`DatabaseError::Memtable`].
    fn written(
        &mut self,
        collection: &str,
        logged: Result<(), Logged<DatabaseError>>,
    ) -> Result<(), DatabaseError> {
        match logged {
            Ok(()) => {
                let now = self.options.clock.now();
                if let Some(c) = self.collections.get_mut(collection) {
                    c.first_write.get_or_insert(now);
                    c.last_write = Some(now);
                }
                Ok(())
            }
            Err(Logged::Rejected(e)) => Err(e.into()),
            Err(Logged::Log(e)) => {
                // Anything but an operation that cannot be a record, which the log never saw.
                if !matches!(e, DatabaseError::Record(_)) {
                    self.poisoned = true;
                }
                Err(e)
            }
        }
    }

    /// Makes the records logged so far durable at `durability`.
    fn reach(&mut self, durability: Durability) -> Result<(), DatabaseError> {
        // An empty batch reaches the level for what is buffered.
        let result = self.wal.append_batch(&[], durability);
        if result.is_err() {
            self.poisoned = true;
        }
        result.map_err(L::wal_error)
    }

    /// Commits if `collection`'s memtable reached the size threshold (SPEC §8.2 step 3).
    fn flush_if_full(&mut self, collection: &str) -> Result<(), DatabaseError> {
        let full = self.collections.get(collection).is_some_and(|c| {
            c.memtable.size_in_bytes() >= self.options.policy.flush.memtable_bytes
        });
        if full {
            // The batch calling this holds its memtable legitimately: no stale-hold check.
            self.commit_unchecked()?;
        }
        Ok(())
    }

    /// Flushes every memtable that holds operations and commits (SPEC §4.5); returns the `seq` of the committed
    /// state, unchanged if there was nothing to flush.
    ///
    /// Every flush commit flushes every collection with operations, whatever triggered it (ADR-0029): `wal_start`
    /// then reaches the end of the log, so no record already in a segment is replayed into a memtable and flushed a
    /// second time after a crash. A commit made while replay is still applying a chunk is the exception (SPEC
    /// §8.6, ROADMAP 6.6.5): `wal_start` stops at that chunk, because the records after the ones already applied
    /// are not in a memtable yet. The next open replays the chunk again, which is harmless (replay is idempotent).
    ///
    /// # Errors
    /// Found while the commit is planned, before anything is written (the database is unchanged and usable):
    /// [`DatabaseError::Segment`] if a segment cannot be built, [`DatabaseError::ReadSegment`] if a committed one
    /// cannot be read to find the documents to tombstone (a corrupt `IdMap`: every commit touching that id fails
    /// until the segment is repaired), [`DatabaseError::Sidecar`] if a sidecar cannot follow the current one, and
    /// [`DatabaseError::Container`] of [`container::Error::Moved`] or [`container::Error::LengthChanged`] if the file was
    /// changed from outside (SPEC §4.5.3), also with nothing to flush. Any
    /// other error poisons the database: the commit may or may not have happened, and a reopen tells.
    ///
    /// Of a [`RemoteWriter`] (SPEC §10.4) only [`DatabaseError::CommitUnknown`] leaves that open.
    /// [`DatabaseError::Fenced`], [`DatabaseError::Lease`], [`DatabaseError::Storage`] and
    /// [`DatabaseError::WriteUnknown`] say that the commit did not happen, though the writes it was to hold may be in the
    /// log, where the next open finds them. They poison it too, but for a `Lease` found before anything was sent.
    pub fn commit(&mut self) -> Result<u64, DatabaseError> {
        self.usable()?;
        self.check_none_held()?;
        self.commit_unchecked()
    }

    /// [`Database::commit`] without the stale-hold check, for a flush inside a running batch.
    fn commit_unchecked(&mut self) -> Result<u64, DatabaseError> {
        self.wal.log().check()?;
        let planned = self.plan_flushes(None)?;
        if planned.is_empty() {
            return Ok(self.manifest.seq());
        }
        self.commit_guarded(planned, ManifestDiff::default(), Structural::None)
    }

    /// Replaces the schema of the collection `proposed` names with the evolution of its current schema into
    /// `proposed` (SPEC §6.2.4, [`CollectionSchema::evolve`]), committing it at once; returns the commit's `seq`,
    /// unchanged if the evolved schema is the current one.
    ///
    /// The commit flushes every memtable first, as [`Database::commit`] does, so its `wal_start` is the end of the
    /// log and no record encoded under the earlier schema is ever replayed with the new one (SPEC §8.2.1, ROADMAP
    /// 6.3.10): a non-`strict` put with extra fields would fail validation once the collection is `strict`. The
    /// collection's segments are opened again with the new schema; older snapshots keep the old one.
    ///
    /// Any change commits and flushes every memtable, a query-time one (`boost`, `strict`, ...) included.
    ///
    /// # Errors
    /// [`DatabaseError::NoSuchCollection`]; [`DatabaseError::Evolution`] for a change §6.2.4 forbids;
    /// [`DatabaseError::Memtable`] if the registry lacks an analyzer of an added field; otherwise as
    /// [`Database::commit`].
    pub fn evolve_collection(&mut self, proposed: &CollectionSchema) -> Result<u64, DatabaseError> {
        self.usable()?;
        self.check_none_held()?;
        let name = proposed.name();
        let c = self.collections.get(name).ok_or_else(|| no_such(name))?;
        let schema = c
            .schema
            .evolve(proposed)
            .map_err(|source| DatabaseError::Evolution {
                collection: name.to_owned(),
                source,
            })?;
        if schema == *c.schema {
            return Ok(self.manifest.seq());
        }
        self.wal.log().check()?;
        let memtable = new_memtable(&schema, &self.options)?;
        let mut segments = Vec::with_capacity(c.segments.len());
        for live in &c.segments {
            let reopened =
                live.segment
                    .reopen(&schema)
                    .map_err(|source| DatabaseError::ReadSegment {
                        collection: name.to_owned(),
                        id: SegmentId::new(live.segment.segment_id()),
                        source,
                    })?;
            segments.push(Arc::new(reopened));
        }
        let planned = self.plan_flushes(None)?;
        let mut diff = ManifestDiff::default();
        change_of(&mut diff, name)?.schema = Some(schema.clone());
        let evolved = Structural::Evolve {
            name: name.to_owned(),
            schema: Arc::new(schema),
            segments,
            memtable,
        };
        self.commit_guarded(planned, diff, evolved)
    }

    /// Drops the collection `name` and all its documents, committing it at once; returns the commit's `seq`.
    ///
    /// The commit flushes every other memtable first, as [`Database::commit`] does, so its `wal_start` is the end of
    /// the log and no record of the dropped collection is ever replayed, also once a collection of the same name is
    /// created again (SPEC §8.2.1, ROADMAP 6.3.10). The collection's segments and sidecars become obsolete
    /// ([`Database::obsolete`]); older snapshots still show it.
    ///
    /// # Errors
    /// [`DatabaseError::NoSuchCollection`]; otherwise as [`Database::commit`].
    pub fn drop_collection(&mut self, name: &str) -> Result<u64, DatabaseError> {
        self.usable()?;
        self.check_none_held()?;
        if !self.collections.contains_key(name) {
            return Err(no_such(name));
        }
        self.wal.log().check()?;
        let planned = self.plan_flushes(Some(name))?;
        let mut diff = ManifestDiff::default();
        diff.collections
            .insert(name.to_owned(), CollectionDiff::Drop);
        self.commit_guarded(planned, diff, Structural::Drop(name.to_owned()))
    }

    /// Refuses a flush of a memtable that indexed a field with a stand-in analyzer (a [`CompactOnlyDatabase`] or a
    /// [`MarkOnlyDatabase`], ADR-0068, ADR-0069): such a memtable never becomes a segment. Checked before
    /// [`Self::plan_flushes`] builds any segment or takes a segment id, and for the whole commit, since every flush
    /// flushes every memtable with operations (but `skip`'s).
    ///
    /// A backstop (defence in depth, ROADMAP 10.4.8): such an open is refused by its pre-scan when the WAL holds a
    /// pending record (SPEC §8.6) of such a collection (`recovery::refuse_pending_skipped`), and nothing else
    /// writes to these handles' memtables, so this never fires unless that rule is broken.
    fn check_no_skipped_flush(&self, skip: Option<&str>) -> Result<(), DatabaseError> {
        let flushed = |s: &&SkippedAnalysis| {
            skip != Some(s.collection.as_str())
                && self
                    .collections
                    .get(&s.collection)
                    .is_some_and(|c| !c.memtable.is_empty())
        };
        match self.skipped.iter().find(flushed) {
            Some(s) => Err(DatabaseError::AnalysisSkipped {
                collection: s.collection.clone(),
                field: s.field.clone(),
                analyzer: s.analyzer.clone(),
            }),
            None => Ok(()),
        }
    }

    /// Plans the flush of every memtable with operations but `skip`'s: builds every segment and sidecar before
    /// anything is written, so a failure here leaves the database as it was.
    fn plan_flushes(&mut self, skip: Option<&str>) -> Result<Vec<Planned>, DatabaseError> {
        self.check_no_skipped_flush(skip)?;
        let mut planned = Vec::new();
        for (name, c) in &self.collections {
            if c.memtable.is_empty() || skip == Some(name.as_str()) {
                continue;
            }
            let merges = &self.merges;
            let taken = |id| {
                merges.reserves(id)
                    || planned
                        .iter()
                        .any(|p: &Planned| p.segment.as_ref().is_some_and(|(s, _)| *s == id))
            };
            let id = new_segment_id(&mut self.options.segment_ids, &self.manifest, taken);
            let meta = SegmentMeta {
                segment_id: id.get(),
                created_at: self.options.clock.unix_micros(),
                merge_generation: 0,
            };
            let registry = &self.options.registry;
            let segment = flush::segment(&c.memtable, registry, meta, self.options.write_options)?;
            let (sidecars, emptied) = plan_sidecars(name, c, self.wal.log_mut())?;
            planned.push(Planned {
                collection: name.clone(),
                mark: self.wal.mark(),
                segment: segment.map(|s| (id, s)),
                sidecars,
                emptied,
                memtable: new_memtable(&c.schema, &self.options)?,
            });
        }
        Ok(planned)
    }

    /// Commits if the [`CommitPolicy`] finds any memtable due at the clock's `now` (ROADMAP 6.3.4), flushing every
    /// memtable with operations ([`Database::commit`]); returns the new `seq` if it committed. Call it periodically:
    /// no thread commits on its own (merge workers only merge, ADR-0032).
    ///
    /// # Errors
    /// As [`Database::commit`].
    pub fn tick(&mut self) -> Result<Option<u64>, DatabaseError> {
        self.usable()?;
        self.check_none_held()?;
        let now = self.options.clock.now();
        let memtables = self.collections.values().map(|c| MemtableState {
            size_in_bytes: c.memtable.size_in_bytes(),
            first_write: c.first_write,
            last_write: c.last_write,
        });
        if self
            .options
            .policy
            .due(memtables, now)
            .iter()
            .all(Option::is_none)
        {
            return Ok(None);
        }
        self.commit().map(Some)
    }
    /// [`Database::commit_planned`]; any failure poisons the database, since the container may hold part of it.
    fn commit_guarded(
        &mut self,
        planned: Vec<Planned>,
        diff: ManifestDiff,
        structural: Structural,
    ) -> Result<u64, DatabaseError> {
        let result = self.commit_planned(planned, diff, structural);
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    /// The commit protocol (SPEC §4.5): the segment and sidecar frames and the WAL records still buffered, synced
    /// (step 1); the
    /// Manifest frame and the superblock slot ([`Container::commit`], steps 2 and 3); then the new state is
    /// published (step 4).
    fn commit_planned(
        &mut self,
        planned: Vec<Planned>,
        mut diff: ManifestDiff,
        structural: Structural,
    ) -> Result<u64, DatabaseError> {
        if let Structural::Drop(name) = &structural {
            // Its records no longer hold `wal_start` back: the commit's is the end of the log (SPEC §8.2.1).
            let mark = self.wal.mark();
            self.wal.flushed(name, mark);
        }
        for p in &planned {
            if let Some((id, flushed)) = &p.segment {
                let log = self.wal.log_mut();
                let location = log.write_segment(&p.collection, *id, &flushed.bytes)?;
                let entry = SegmentEntry {
                    id: *id,
                    doc_count: flushed.doc_count,
                    size: u64::try_from(flushed.bytes.len()).unwrap_or(u64::MAX),
                    location,
                    tombstones: None,
                };
                change_of(&mut diff, &p.collection)?.added.push(entry);
            }
            // Before `commit_point`, so this commit advances `wal_start` past the flushed records (SPEC §8.2.1).
            self.wal.flushed(&p.collection, p.mark);
        }
        // The sidecars that delete the older versions, after the new segments (SPEC §8.3).
        self.append_sidecars(&planned, &mut diff)?;
        let next = self.commit_diff(diff)?;

        // Durable: step 4. The new segments are opened from the bytes just written: an open checks their frames.
        let seq = next.seq();
        let evolved_memtable = self.apply_structural(structural, seq)?;
        for p in planned {
            self.publish_flush(p, &next, seq)?;
        }
        if let Some((name, memtable)) = evolved_memtable
            && let Some(c) = self.collections.get_mut(&name)
        {
            // Replaces the empty memtable the flush planned with the old schema.
            c.memtable = memtable;
        }
        self.manifest = Arc::new(next);
        self.publish(snapshot_of(&self.manifest, &self.collections));
        Ok(self.manifest.seq())
    }

    /// Step 4 for one flush of a durable commit `seq`, whose manifest is `next` (`self.manifest` is still the one it
    /// built on): applies its sidecars, removes the segments it emptied (ROADMAP 6.4.6), opens its segment and swaps
    /// in its empty memtable.
    fn publish_flush(
        &mut self,
        p: Planned,
        next: &Manifest,
        seq: u64,
    ) -> Result<(), DatabaseError> {
        let Some(c) = self.collections.get_mut(&p.collection) else {
            return Ok(());
        };
        for PlannedSidecar { index, sidecar, .. } in p.sidecars {
            let live = c.segments.get_mut(index).ok_or(DatabaseError::Internal {
                what: "a tombstoned segment is not open",
            })?;
            let version = sidecar.version();
            let segment = sidecar.segment_id();
            // `TombstoneSidecar::new` checked every docid against the segment's count.
            let tombstones = live
                .segment
                .tombstones(sidecar.into_deleted())
                .map_err(|_| DatabaseError::Internal {
                    what: "a planned sidecar does not fit its segment",
                })?;
            let superseded = live.deleted.replace((version, Arc::new(tombstones)));
            if let Some((_, old)) = superseded {
                // Older snapshots may still read it (SPEC §8.3).
                let entry = self
                    .manifest
                    .collection(&p.collection)
                    .and_then(|e| e.segment(segment));
                if let Some(t) = entry.and_then(|e| e.tombstones) {
                    let kind = ObsoleteKind::Sidecar {
                        segment,
                        version: t.version,
                    };
                    let pin = Pin::sidecar(&old);
                    self.merges
                        .obsolete
                        .retire(&p.collection, kind, t.location, seq, pin);
                }
            }
        }
        // After the sidecars, which name segments by index; before the new segment, which goes last.
        let mut emptied: Vec<usize> = p.emptied.iter().map(|e| e.index).collect();
        emptied.sort_unstable();
        for index in emptied.into_iter().rev() {
            if index >= c.segments.len() {
                return Err(DatabaseError::Internal {
                    what: "an emptied segment is not open",
                });
            }
            let live = c.segments.remove(index);
            let id = SegmentId::new(live.segment.segment_id());
            let entry = self
                .manifest
                .collection(&p.collection)
                .and_then(|e| e.segment(id))
                .ok_or(DatabaseError::Internal {
                    what: "an emptied segment is not in the manifest",
                })?;
            self.merges
                .obsolete
                .retire_segment(&p.collection, &live, entry, seq);
        }
        if let Some((id, flushed)) = p.segment {
            let entry = next
                .collection(&p.collection)
                .and_then(|e| e.segment(id))
                .ok_or(DatabaseError::Internal {
                    what: "a committed segment is not in its manifest",
                })?;
            let source = ByteSource::new(flushed.bytes);
            let cache = &self.block_cache;
            let segment = open_checked(source, &p.collection, entry, &c.schema, cache)?;
            c.segments.push(LiveSegment::new(segment, None));
        }
        c.memtable = p.memtable;
        c.first_write = None;
        c.last_write = None;
        Ok(())
    }

    /// Applies `structural` to the writer's state once the commit `seq` is durable. Runs before the flushed segments
    /// are opened, so an evolved collection's opens with the new schema too. Returns the evolved collection's empty
    /// memtable, which replaces the one its flush planned with the old schema.
    fn apply_structural(
        &mut self,
        structural: Structural,
        seq: u64,
    ) -> Result<Option<(String, Memtable)>, DatabaseError> {
        match structural {
            Structural::None => {}
            Structural::Create(name, collection) => {
                self.collections.insert(name, collection);
            }
            Structural::Evolve {
                name,
                schema,
                segments,
                memtable,
            } => {
                let c = self
                    .collections
                    .get_mut(&name)
                    .ok_or(DatabaseError::Internal {
                        what: "an evolved collection is not open",
                    })?;
                if segments.len() != c.segments.len() {
                    return Err(DatabaseError::Internal {
                        what: "an evolved collection's segments changed while its commit was planned",
                    });
                }
                c.schema = schema;
                // The evolved schema's analyzers, as its new memtable indexes with them.
                c.compiler = Arc::new(memtable.query_compiler());
                for (live, reopened) in c.segments.iter_mut().zip(segments) {
                    live.reopened(reopened);
                }
                return Ok(Some((name, memtable)));
            }
            Structural::Drop(name) => {
                let (Some(c), Some(entry)) = (
                    self.collections.remove(&name),
                    self.manifest.collection(&name),
                ) else {
                    return Err(DatabaseError::Internal {
                        what: "a dropped collection is not open",
                    });
                };
                // Its snapshots may still count searches: those after the drop are not kept (ROADMAP 8.3.3).
                self.relaxation_dropped = self.relaxation_dropped.plus(&c.relaxation.load());
                for live in &c.segments {
                    let entry = entry
                        .segment(SegmentId::new(live.segment.segment_id()))
                        .ok_or(DatabaseError::Internal {
                            what: "a dropped segment is not in the manifest",
                        })?;
                    self.merges.obsolete.retire_segment(&name, live, entry, seq);
                }
            }
        }
        Ok(None)
    }

    /// Steps 1 (the WAL's part) to 3 of the commit protocol (SPEC §4.5) for `diff`, whose frames are appended: writes
    /// and syncs the WAL records still buffered, takes `wal_start`, syncs, appends the Manifest frame and writes the
    /// superblock slot. Returns the committed manifest; the caller publishes it.
    fn commit_diff(&mut self, mut diff: ManifestDiff) -> Result<Manifest, DatabaseError> {
        let mut wal_start = self.wal.commit_point().map_err(L::wal_error)?;
        if let Some(chunk) = self.replaying {
            wal_start = wal_start.min(chunk);
        }
        let wal_start = wal_start.max(self.manifest.wal_start());
        self.wal.log_mut().sync_objects()?;
        diff.wal_start = Some(wal_start);
        let next = self.manifest.apply(&diff)?;
        let encoded = next.encode()?;
        self.wal.log_mut().commit_manifest(&next, encoded.into())?;
        Ok(next)
    }

    /// Appends the tombstone sidecar frames of `planned` and adds each as an updated entry to `diff`, and removes the
    /// segments `planned` empties (SPEC §8.3).
    fn append_sidecars(
        &mut self,
        planned: &[Planned],
        diff: &mut ManifestDiff,
    ) -> Result<(), DatabaseError> {
        for p in planned {
            for PlannedSidecar { sidecar, bytes, .. } in &p.sidecars {
                let log = self.wal.log_mut();
                let location = log.write_sidecar(&p.collection, sidecar, bytes)?;
                let mut entry = *self
                    .manifest
                    .collection(&p.collection)
                    .and_then(|e| e.segment(sidecar.segment_id()))
                    .ok_or(DatabaseError::Internal {
                        what: "a tombstoned segment is not in the manifest",
                    })?;
                entry.tombstones = Some(crate::manifest::Tombstones {
                    version: sidecar.version(),
                    deleted: sidecar.deleted_count(),
                    location,
                });
                change_of(diff, &p.collection)?.updated.push(entry);
            }
            for e in &p.emptied {
                change_of(diff, &p.collection)?
                    .removed
                    .insert(e.id, e.version);
            }
        }
        Ok(())
    }
}

/// The change of collection `name` in `diff`, added if it has none. A flush never changes a collection the same commit
/// creates or drops: a segment or sidecar recorded elsewhere would be written but not referenced, its deletions
/// visible until a reopen.
fn change_of<'d>(
    diff: &'d mut ManifestDiff,
    name: &str,
) -> Result<&'d mut CollectionChange, DatabaseError> {
    let entry = diff
        .collections
        .entry(name.to_owned())
        .or_insert_with(|| CollectionDiff::Change(CollectionChange::default()));
    match entry {
        CollectionDiff::Change(change) => Ok(change),
        _ => Err(DatabaseError::Internal {
            what: "a flush of a collection the commit creates or drops",
        }),
    }
}

/// An empty memtable for `schema`, with the analyzers of `options`.
fn new_memtable(
    schema: &CollectionSchema,
    options: &DatabaseOptions,
) -> Result<Memtable, MemtableError> {
    let memtable = Memtable::new(schema, &options.registry)?;
    #[cfg(test)]
    let memtable = match options.memtable_max_docs {
        Some(max) => memtable.with_max_docs(max),
        None => memtable,
    };
    Ok(memtable)
}

fn no_such(name: &str) -> DatabaseError {
    DatabaseError::NoSuchCollection {
        name: name.to_owned(),
    }
}

/// The next tombstone sidecar of each committed segment of `c` that holds a live version of an id `c`'s memtable
/// has an operation for, by the segment's index (SPEC §8.3, ROADMAP 6.4.3), each checked to keep every deletion of
/// the current one. Every segment is searched, not only the newest holding the id, so copies left live by earlier
/// builds are deleted too (ADR-0030). A segment left without a live document gets no sidecar: it is listed in the
/// second vector, for the commit to remove (ROADMAP 6.4.6). `log` numbers them.
fn plan_sidecars<L: CommitLog>(
    name: &str,
    c: &Collection,
    log: &mut L,
) -> Result<(Vec<PlannedSidecar>, Vec<Emptied>), DatabaseError> {
    let mut added: BTreeMap<usize, RoaringBitmap> = BTreeMap::new();
    if c.segments.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    c.memtable.for_each_id(|id| {
        let id = std::str::from_utf8(id).map_err(|_| DatabaseError::Internal {
            what: "a memtable id is not UTF-8",
        })?;
        for (index, live) in c.segments.iter().enumerate() {
            let found = live
                .view()
                .docid_of(id)
                .map_err(|source| DatabaseError::ReadSegment {
                    collection: name.to_owned(),
                    id: SegmentId::new(live.segment.segment_id()),
                    source,
                })?;
            if let Some(docid) = found {
                added.entry(index).or_default().insert(docid);
            }
        }
        Ok::<(), DatabaseError>(())
    })?;
    let none = RoaringBitmap::new();
    let mut sidecars = Vec::with_capacity(added.len());
    let mut emptied = Vec::new();
    for (index, new) in added {
        let live = c.segments.get(index).ok_or(DatabaseError::Internal {
            what: "a tombstoned segment is not open",
        })?;
        let id = SegmentId::new(live.segment.segment_id());
        let invalid = |source| DatabaseError::Sidecar {
            collection: name.to_owned(),
            id,
            source,
        };
        let (version, current) = live
            .deleted
            .as_ref()
            .map_or((0, &none), |(v, t)| (*v, t.docids()));
        let doc_count = live.segment.doc_count();
        let all = current | &new;
        if all.len() == u64::from(doc_count) {
            emptied.push(Emptied { index, id, version });
            continue;
        }
        let next = log.next_sidecar(version).ok_or(invalid(NO_VERSION))?;
        let sidecar = TombstoneSidecar::new(id, next, doc_count, all).map_err(invalid)?;
        L::check_follows(&sidecar, version, current).map_err(invalid)?;
        let bytes = sidecar.encode().map_err(invalid)?.into();
        sidecars.push(PlannedSidecar {
            index,
            sidecar,
            bytes,
        });
    }
    Ok((sidecars, emptied))
}

/// A sidecar that cannot be numbered.
const NO_VERSION: SidecarError = SidecarError::Invalid {
    what: "no sidecar version is left",
};

/// A random segment id that no segment of `manifest` has, nor any that `taken` reports: planned in the same
/// commit, or the output of a merge in flight (SPEC §8.7.1).
fn new_segment_id(
    ids: &mut SegmentIds,
    manifest: &Manifest,
    taken: impl Fn(SegmentId) -> bool,
) -> SegmentId {
    loop {
        let id = SegmentId::new(ids.next_id());
        let in_manifest = manifest.collections().any(|c| c.segment(id).is_some());
        if !in_manifest && !taken(id) {
            return id;
        }
    }
}

/// [`open_source`] for a segment this handle publishes (a flush's; a merge's goes through [`publish_verified`]) or a
/// refresh takes in after its open: its FSTs are checked now, so the first query after a publish does not pay for the
/// walk (ADR-0072). Only the open sequence leaves them to their first use.
fn open_checked(
    source: ByteSource,
    collection: &str,
    entry: &SegmentEntry,
    schema: &CollectionSchema,
    cache: &Arc<BlockCache>,
) -> Result<Arc<Segment>, DatabaseError> {
    let segment = open_source(source, collection, entry, schema, cache)?;
    check_now(&segment, collection, entry)?;
    Ok(segment)
}

/// The merged `segment`, which a merge worker opened through the database's cache and verified in full (ADR-0032),
/// published as `entry`: its footer checked against the entry, as [`open_source`] does, and its FSTs, as
/// [`open_checked`] does. That check costs nothing here: the worker's verify ran it on this instance, which keeps each
/// FST's result (ADR-0072), so the writer's commit path no longer walks the output's FSTs a second time (ROADMAP
/// 15.2.47). The checks a merged segment passes before it becomes visible are the ones it passed before.
fn publish_verified(
    segment: Segment,
    collection: &str,
    entry: &SegmentEntry,
) -> Result<Arc<Segment>, DatabaseError> {
    check_entry(&segment, collection, entry)?;
    check_now(&segment, collection, entry)?;
    Ok(Arc::new(segment))
}

/// Checks every FST of `segment`, the segment of `entry` in `collection`, now ([`Segment::check_fsts`]).
fn check_now(
    segment: &Segment,
    collection: &str,
    entry: &SegmentEntry,
) -> Result<(), DatabaseError> {
    segment
        .check_fsts()
        .map_err(|source| DatabaseError::OpenSegment {
            collection: collection.to_owned(),
            id: entry.id,
            source,
        })
}

/// Opens the bytes of the segment `entry` describes, reading its blocks through `cache` (the database's, SPEC §10.6),
/// and checks its footer against the entry. Its FSTs are left to their first use (ADR-0072): the open sequence's.
fn open_source(
    source: ByteSource,
    collection: &str,
    entry: &SegmentEntry,
    schema: &CollectionSchema,
    cache: &Arc<BlockCache>,
) -> Result<Arc<Segment>, DatabaseError> {
    let segment =
        Segment::open_with_cache(source, schema, Arc::clone(cache)).map_err(|source| {
            DatabaseError::OpenSegment {
                collection: collection.to_owned(),
                id: entry.id,
                source,
            }
        })?;
    check_entry(&segment, collection, entry)?;
    Ok(Arc::new(segment))
}

/// [`open_source`] for a segment read by ranges (SPEC §8.7.1, §10.6, ADR-0073): its footer, tables and raw sections
/// are read and checked now, its blocks when they are decoded.
fn open_ranged(
    ranges: Arc<dyn SegmentRanges>,
    collection: &str,
    entry: &SegmentEntry,
    schema: &CollectionSchema,
    cache: &Arc<BlockCache>,
) -> Result<Arc<Segment>, DatabaseError> {
    let segment = Segment::open_ranged(ranges, schema, Arc::clone(cache)).map_err(|source| {
        DatabaseError::OpenSegment {
            collection: collection.to_owned(),
            id: entry.id,
            source,
        }
    })?;
    check_entry(&segment, collection, entry)?;
    Ok(Arc::new(segment))
}

/// Checks the footer of `segment` against `entry`, the manifest's entry for it in `collection` (SPEC §8.7.1).
fn check_entry(
    segment: &Segment,
    collection: &str,
    entry: &SegmentEntry,
) -> Result<(), DatabaseError> {
    let mismatch = |field| DatabaseError::SegmentMismatch {
        collection: collection.to_owned(),
        id: entry.id,
        field,
    };
    if segment.segment_id() != entry.id.get() {
        return Err(mismatch("segment_id"));
    }
    if segment.doc_count() != entry.doc_count {
        return Err(mismatch("doc_count"));
    }
    Ok(())
}

fn snapshot_of(manifest: &Arc<Manifest>, collections: &BTreeMap<String, Collection>) -> Snapshot {
    Snapshot {
        manifest: Arc::clone(manifest),
        collections: collections
            .iter()
            .map(|(name, c)| {
                let snapshot = CollectionSnapshot {
                    seq: manifest.seq(),
                    schema: Arc::clone(&c.schema),
                    segments: c.segments.iter().map(|s| Arc::clone(&s.segment)).collect(),
                    tombstones: c
                        .segments
                        .iter()
                        .map(|s| s.deleted.as_ref().map(|(_, t)| Arc::clone(t)))
                        .collect(),
                    memtable: c.memtable.reader(),
                    statistics: Arc::default(),
                    hidden: Arc::default(),
                    relaxation: Arc::clone(&c.relaxation),
                    facets: Arc::default(),
                    compiler: Arc::clone(&c.compiler),
                };
                (name.clone(), snapshot)
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use persia_storage::container::sim::SimFile;

    use super::*;
    use crate::document::Value;
    use crate::schema::{FieldKind, SchemaBuilder, TextOptions};

    /// A manifest error is in `DatabaseError::Manifest`'s message and not also its `source()` (ROADMAP 10.5.52):
    /// a printer that joins the chain of causes shows it once.
    #[test]
    fn a_manifest_error_is_shown_by_the_message_alone() {
        let manifest = ManifestError::UnsupportedAnalyzer {
            offset: 40,
            field: "body".into(),
            analyzer: "es@9".into(),
        };
        let shown = manifest.to_string();
        let error = DatabaseError::from(manifest);
        assert!(matches!(error, DatabaseError::Manifest(_)), "{error:?}");
        assert_eq!(error.to_string(), format!("manifest: {shown}"));
        assert!(std::error::Error::source(&error).is_none(), "{error:?}");
    }

    /// A memtable left held by a batch that unwound poisons the database at the next write to it, instead of taking
    /// writes no reader sees (ROADMAP 6.3.12).
    #[test]
    fn a_stale_hold_poisons_instead_of_hiding_writes() {
        let schema = SchemaBuilder::new("a")
            .field("t", FieldKind::Text(TextOptions::default()))
            .build()
            .unwrap();
        let t = schema.field("t").unwrap().id();
        let doc = |id: &str| Document::new(id).with(t, Value::String("x".into()));
        let mut db =
            Database::create_on(SimFile::new(), [3; 16], DatabaseOptions::default()).unwrap();
        db.create_collection(schema).unwrap();
        db.put("a", &doc("seen"), Durability::Fsync).unwrap();
        // What an unwinding `put_batch` leaves behind.
        db.collections.get("a").unwrap().memtable.hold();
        assert!(matches!(
            db.put("a", &doc("hidden"), Durability::Fsync),
            Err(DatabaseError::Poisoned)
        ));
        // The engine alone knows: no write of the file failed.
        assert!(db.is_poisoned() && !db.container().is_poisoned());
        assert!(matches!(
            db.delete("a", "seen", Durability::Fsync),
            Err(DatabaseError::Poisoned)
        ));
        assert!(matches!(db.commit(), Err(DatabaseError::Poisoned)));
        let memtable = db.snapshot().collection("a").unwrap().memtable();
        assert_eq!(memtable.live_count(), 1);
        // A batch that returns leaves nothing held.
        let mut db =
            Database::create_on(SimFile::new(), [4; 16], DatabaseOptions::default()).unwrap();
        db.create_collection(SchemaBuilder::new("a").build().unwrap())
            .unwrap();
        db.put_batch(
            "a",
            &[Document::new("x"), Document::new("y")],
            Durability::Fsync,
        )
        .unwrap();
        assert!(!db.collections.get("a").unwrap().memtable.is_held());
    }

    /// The operations that flush every memtable refuse a stale hold too, before publishing anything: a commit, a
    /// tick, a schema change and a drop each poison the database and leave the held documents unpublished.
    #[test]
    fn a_stale_hold_poisons_every_flush_before_it_publishes() {
        type Op = fn(&mut Database<SimFile>, &CollectionSchema) -> Result<(), DatabaseError>;
        let schema = || {
            SchemaBuilder::new("a")
                .field("t", FieldKind::Text(TextOptions::default()))
                .build()
                .unwrap()
        };
        let t = schema().field("t").unwrap().id();
        let ops: [(&str, Op); 4] = [
            ("commit", |db, _| db.commit().map(drop)),
            ("tick", |db, _| db.tick().map(drop)),
            ("evolve", |db, s| db.evolve_collection(s).map(drop)),
            ("drop", |db, _| db.drop_collection("a").map(drop)),
        ];
        for (name, op) in ops {
            let mut db =
                Database::create_on(SimFile::new(), [5; 16], DatabaseOptions::default()).unwrap();
            db.create_collection(schema()).unwrap();
            let seq = db.seq();
            db.put(
                "a",
                &Document::new("held").with(t, Value::String("x".into())),
                Durability::Fsync,
            )
            .unwrap();
            db.collections.get("a").unwrap().memtable.hold();
            assert!(
                matches!(op(&mut db, &schema()), Err(DatabaseError::Poisoned)),
                "{name}"
            );
            assert_eq!(db.seq(), seq, "{name}: nothing committed");
            let snapshot = db.snapshot();
            let a = snapshot.collection("a").unwrap();
            assert!(a.segments().is_empty(), "{name}: nothing flushed");
        }
    }
}
