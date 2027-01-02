//! A reader of a database in an object store (SPEC §10.4 step 4, ROADMAP 12.3.3, 12.3.7).
//!
//! It opens what the newest manifest under `manifests/` names, through any [`Storage`], and never writes. It finds that
//! manifest by `list` only, since asking for the next key can meet one a deletion freed and a late create took
//! (ADR-0081 rule 9), and a refresh never goes to a lower `seq` or fence token.
//!
//! It shows **commits only**: what the log holds (ADR-0082) is the writer's until a commit has it, so its memtables stay
//! empty.

use core::ops::Range;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use arc_swap::ArcSwap;
use bytes::Bytes;
use persia_analysis::AnalyzerRegistry;
use persia_format::Corruption;
use persia_format::source::ByteSource;
use persia_storage::{Error as StorageError, ErrorKind, Key, KeyPrefix, Storage};

use super::super::objects::CommittedObjects;
use super::super::recovery::load_collections;
use super::super::{DatabaseError, Snapshot, check_analyzers, snapshot_of};
use super::{
    Analysis, Live, ReadOnlyOptions, Refreshed, SkippedAnalysis, skip_unregistered, take_manifest,
};
use crate::manifest::{
    Layout, MAX_MANIFEST_LEN, Manifest, ManifestCorruption, ManifestError, SegmentEntry,
};
use crate::memtable::Memtable;
use crate::segment::{BlockCache, CacheStats, ReadError, SegmentRanges};

const MANIFESTS: &str = "manifests/";

/// A read-only database in an object store: what its newest manifest names (SPEC §10.4).
///
/// It shows committed documents only. Segments are read by ranges, each block when a search first needs it, through the
/// block cache (SPEC §10.6). Nothing is written, and no lease is taken.
///
/// ```
/// use std::sync::Arc;
///
/// use persia_engine::db::{DatabaseError, ReadOnlyOptions, RemoteDatabase};
/// use persia_storage::memory::MemoryStorage;
///
/// let empty = Arc::new(MemoryStorage::new());
/// let opened = RemoteDatabase::open(empty, &ReadOnlyOptions::new());
/// assert!(matches!(opened, Err(DatabaseError::NoDatabase)));
/// ```
pub struct RemoteDatabase {
    objects: RemoteObjects,
    /// What readers see; a refresh swaps it.
    state: ArcSwap<State>,
    /// The open's registry with the built-ins added.
    registry: AnalyzerRegistry,
    analysis: Analysis,
    block_cache: Arc<BlockCache>,
    /// A refresh holds it throughout, so refreshes run one at a time; readers never take it.
    live: Mutex<Live>,
}

#[derive(Debug)]
struct State {
    /// How the manifest object shown was listed.
    listed: Listed,
    snapshot: Arc<Snapshot>,
    skipped: Vec<SkippedAnalysis>,
}

impl fmt::Debug for RemoteDatabase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteDatabase")
            .field("seq", &self.seq())
            .finish_non_exhaustive()
    }
}

impl RemoteDatabase {
    /// Opens the database in `storage`, whose keys are those of SPEC §10.4 (a store for a URL with a prefix adds the
    /// prefix itself). [`ReadOnlyOptions::mapped_reads`] does not apply.
    ///
    /// # Errors
    /// [`DatabaseError::NoDatabase`] if the store holds no manifest; [`DatabaseError::MissingObject`] if the newest one
    /// names an object that is not there; [`DatabaseError::UnregisteredAnalyzer`]; a corruption; or
    /// [`DatabaseError::Storage`].
    pub fn open(
        storage: Arc<dyn Storage>,
        options: &ReadOnlyOptions,
    ) -> Result<Self, DatabaseError> {
        super::super::unicode_tables::report_once();
        let objects = RemoteObjects(storage);
        let registry = options.registry.clone().with_builtins();
        let block_cache = options.cache();
        let (state, live) = objects.with_newest(|newest| {
            let found = newest.ok_or(DatabaseError::NoDatabase)?;
            let manifest = objects.manifest(found)?;
            let analysis = (&registry, options.analysis);
            opened(&objects, manifest, found.listed, analysis, &block_cache)
        })?;
        Ok(Self {
            objects,
            state: ArcSwap::from_pointee(state),
            registry,
            analysis: options.analysis,
            block_cache,
            live: Mutex::new(live),
        })
    }

    /// The `seq` of the commit shown.
    pub fn seq(&self) -> u64 {
        self.state.load().snapshot.seq()
    }

    /// The manifest shown.
    pub fn manifest(&self) -> Arc<Manifest> {
        Arc::clone(&self.state.load().snapshot.manifest)
    }

    /// What the open, or the last refresh, found.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(&self.state.load().snapshot)
    }

    /// The `text` fields whose analysis is skipped ([`ReadOnlyOptions::skip_unregistered_analysis`]).
    pub fn skipped_analysis(&self) -> Vec<SkippedAnalysis> {
        self.state.load().skipped.clone()
    }

    /// The counters of the cache every segment is read through.
    pub fn block_cache_stats(&self) -> CacheStats {
        self.block_cache.stats()
    }

    /// Goes to the newest manifest, if it is not the one shown. A [`Snapshot`] taken before keeps what it holds, as
    /// long as the store keeps its objects (SPEC §9.5: the grace period). With nothing new this costs one `list`, where
    /// the store reports times. A manifest put again under the `seq` shown (another
    /// copy of the database) reloads everything.
    ///
    /// [`Refreshed::Incremental`] (with no records) opened only the segments whose manifest entry changed;
    /// [`Refreshed::Reloaded`] opened all of them, since a collection was dropped, its schema
    /// changed, or the manifest shown was put again.
    ///
    /// # Errors
    /// Nothing readers see changes on an error. [`DatabaseError::WentBack`] for a newest manifest with a lower `seq` or
    /// fence token than the one shown; otherwise as [`RemoteDatabase::open`].
    pub fn refresh(&self) -> Result<Refreshed, DatabaseError> {
        // A refresh that panicked may have stopped between its changes of `live` and of the state: reload.
        let mut live = self.live.lock().unwrap_or_else(|poisoned| {
            let mut live = poisoned.into_inner();
            live.broken = true;
            self.live.clear_poison();
            live
        });
        let shown = self.state.load_full();
        let current = &shown.snapshot.manifest;
        let went_back = |found_seq, found_token| DatabaseError::WentBack {
            current_seq: current.seq(),
            current_token: current.fence_token(),
            found_seq,
            found_token,
        };
        self.objects.with_newest(|newest| {
            let found = newest.ok_or_else(|| went_back(0, 0))?;
            let (seq, listed) = (found.seq, found.listed);
            if seq == current.seq() && listed.is_same(shown.listed) {
                return Ok(Refreshed::Unchanged);
            }
            let next = self.objects.manifest(found)?;
            if seq < current.seq() || next.fence_token() < current.fence_token() {
                return Err(went_back(seq, next.fence_token()));
            }
            // Without times an idle refresh gets here too.
            if next == **current && listed.modified.is_none() {
                return Ok(Refreshed::Unchanged);
            }
            // Another copy of the database, whose sidecars can differ under equal entries: nothing is reused.
            let replaced = seq == current.seq();
            let kept = live.manifest.collections().all(|old| {
                next.collection(old.name())
                    .is_some_and(|c| c.schema() == old.schema())
            });
            let analysis = (&self.registry, self.analysis);
            if live.broken || replaced || !kept {
                let (state, reloaded) =
                    opened(&self.objects, next, listed, analysis, &self.block_cache)?;
                self.state.store(Arc::new(state));
                *live = reloaded;
                return Ok(Refreshed::Reloaded { seq });
            }
            let skipped =
                take_manifest(&mut live, &self.objects, next, analysis, &self.block_cache)?;
            self.state.store(Arc::new(State {
                listed,
                snapshot: Arc::new(snapshot_of(&live.manifest, &live.collections)),
                skipped,
            }));
            Ok(Refreshed::Incremental { seq, records: 0 })
        })
    }
}

/// Opens everything `manifest` names, whose object was listed as `listed`.
fn opened(
    objects: &RemoteObjects,
    manifest: Manifest,
    listed: Listed,
    (registry, analysis): (&AnalyzerRegistry, Analysis),
    cache: &Arc<BlockCache>,
) -> Result<(State, Live), DatabaseError> {
    let mut registry = registry.clone();
    let mut skipped = Vec::new();
    let memtable = |name: &str, schema: &_| {
        if analysis == Analysis::SkipUnregistered {
            skip_unregistered(name, schema, &mut registry, &mut skipped)?;
        }
        check_analyzers(name, schema, &registry)?;
        Ok(Memtable::new(schema, &registry)?)
    };
    let collections: BTreeMap<_, _> = load_collections(&manifest, objects, cache, memtable, || {})?;
    let manifest = Arc::new(manifest);
    let state = State {
        listed,
        snapshot: Arc::new(snapshot_of(&manifest, &collections)),
        skipped,
    };
    let live = Live {
        manifest,
        collections,
        broken: false,
    };
    Ok((state, live))
}

/// The objects of a database in a store, under the keys of SPEC §10.4.
pub(in crate::db) struct RemoteObjects(pub(in crate::db) Arc<dyn Storage>);

impl fmt::Debug for RemoteObjects {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteObjects").finish_non_exhaustive()
    }
}

impl RemoteObjects {
    /// Runs `take` on the newest manifest (`None` without one). When an object is missing, a reader may have been
    /// overtaken by a garbage collection, which deletes only what newer manifests no longer name: if there is a newer
    /// manifest by then, `take` runs again on it. Otherwise the object is lost ([`DatabaseError::MissingObject`]).
    /// Each turn needs a higher `seq`, so it ends once the writer pauses.
    pub(in crate::db) fn with_newest<T>(
        &self,
        mut take: impl FnMut(Option<&Found>) -> Result<T, DatabaseError>,
    ) -> Result<T, DatabaseError> {
        let mut newest = self.newest()?;
        loop {
            let error = match take(newest.as_ref()) {
                Ok(taken) => return Ok(taken),
                Err(error) => error,
            };
            let (Some(object), Some(found)) = (missing(&error), &newest) else {
                return Err(error);
            };
            let again = self.newest()?;
            if again.as_ref().is_none_or(|again| again.seq <= found.seq) {
                return Err(DatabaseError::MissingObject {
                    seq: found.seq,
                    object,
                });
            }
            newest = again;
        }
    }

    /// The manifest object with the highest `seq`. Keys that are not a manifest's are passed over.
    pub(in crate::db) fn newest(&self) -> Result<Option<Found>, DatabaseError> {
        let prefix = KeyPrefix::new(MANIFESTS).map_err(StorageError::from)?;
        let listed = self.0.list(&prefix)?;
        Ok(listed
            .into_iter()
            .filter_map(|meta| {
                Some(Found {
                    seq: manifest_seq(meta.key.as_str())?,
                    key: meta.key,
                    listed: Listed {
                        size: meta.size,
                        modified: meta.last_modified,
                    },
                })
            })
            .max_by_key(|found| found.seq))
    }

    /// Reads and checks the manifest `found`.
    pub(in crate::db) fn manifest(&self, found: &Found) -> Result<Manifest, DatabaseError> {
        let len = usize::try_from(found.listed.size).unwrap_or(usize::MAX);
        if len > MAX_MANIFEST_LEN {
            // Before it is downloaded.
            return Err(ManifestError::Corrupt {
                offset: 0,
                reason: ManifestCorruption::TooLarge { len },
            }
            .into());
        }
        let manifest = Manifest::decode(&self.0.get(&found.key)?)?;
        if manifest.seq() != found.seq {
            return Err(DatabaseError::ManifestKey {
                key: found.seq,
                manifest: manifest.seq(),
            });
        }
        manifest.check_layout(Layout::Objects)?;
        Ok(manifest)
    }
}

/// A listed manifest object.
pub(in crate::db) struct Found {
    pub(in crate::db) seq: u64,
    pub(in crate::db) key: Key,
    listed: Listed,
}

/// What a listing says of a manifest object besides its key.
#[derive(Debug, Clone, Copy)]
struct Listed {
    size: u64,
    modified: Option<SystemTime>,
}

impl Listed {
    /// Whether both describe the same object under one key. Without a time nothing tells.
    fn is_same(self, other: Self) -> bool {
        self.size == other.size && self.modified.is_some() && self.modified == other.modified
    }
}

/// The key of the manifest of commit `seq`.
pub(in crate::db) fn manifest_key(seq: u64) -> String {
    format!("{MANIFESTS}{seq:020}.mf")
}

/// The `seq` in `manifests/<seq:020>.mf`; `None` for any other key, and for `seq` 0, which no commit has.
fn manifest_seq(key: &str) -> Option<u64> {
    numbered(key, MANIFESTS, ".mf").filter(|seq| *seq > 0)
}

/// The number in `<prefix><20 digits><suffix>`; `None` for any other key.
pub(in crate::db) fn numbered(key: &str, prefix: &str, suffix: &str) -> Option<u64> {
    let digits = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
    if digits.len() != 20 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The object `error` says is not there, if that is what it says.
fn missing(error: &DatabaseError) -> Option<String> {
    match error {
        DatabaseError::Storage(StorageError::NotFound { key }) => Some(key.as_str().to_owned()),
        DatabaseError::OpenSegment {
            source:
                ReadError::Store {
                    kind: ErrorKind::NotFound,
                    message,
                    ..
                },
            ..
        } => Some(message.clone()),
        _ => None,
    }
}

impl CommittedObjects for RemoteObjects {
    fn open_ranges(
        &self,
        key: &Key,
        entry: &SegmentEntry,
    ) -> persia_storage::Result<Option<Arc<dyn SegmentRanges>>> {
        Ok(Some(Arc::new(RemoteSegment {
            storage: Arc::clone(&self.0),
            key: key.clone(),
            len: entry.size,
        })))
    }

    fn read_segment(&self, key: &Key, entry: &SegmentEntry) -> persia_storage::Result<ByteSource> {
        self.0.get_range(key, 0..entry.size)
    }

    fn read_sidecar(&self, key: &Key) -> persia_storage::Result<Bytes> {
        self.0.get(key)
    }
}

/// A segment object read by ranges. Its offsets are the object's own.
struct RemoteSegment {
    storage: Arc<dyn Storage>,
    key: Key,
    /// The length its manifest entry gives.
    len: u64,
}

impl fmt::Debug for RemoteSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteSegment")
            .field("key", &self.key)
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

impl SegmentRanges for RemoteSegment {
    fn len(&self) -> u64 {
        self.len
    }

    fn base_offset(&self) -> u64 {
        0
    }

    fn read(&self, range: Range<u64>) -> Result<ByteSource, ReadError> {
        self.storage
            .get_range(&self.key, range.clone())
            .map_err(|e| read_error(&range, e))
    }

    fn read_whole(&self) -> Result<ByteSource, ReadError> {
        let whole = 0..self.len;
        let bytes = self
            .storage
            .get(&self.key)
            .map_err(|e| read_error(&whole, e))?;
        // Also an object longer than its entry says.
        persia_storage::range_source(&self.key, whole.clone(), bytes)
            .map_err(|e| read_error(&whole, e))
    }
}

/// A store's error while a segment reads `range`: a corruption stays one, anything else is a [`ReadError::Store`],
/// which is not about the bytes and is not kept.
fn read_error(range: &Range<u64>, error: StorageError) -> ReadError {
    match error {
        StorageError::Corrupt { source, .. } => ReadError::Format(source),
        StorageError::ShortRead {
            requested,
            returned,
            ..
        } => ReadError::Format(persia_format::Error::Corrupt {
            offset: requested.start,
            reason: Corruption::UnexpectedEof {
                needed: requested.end.saturating_sub(requested.start),
                available: returned,
            },
        }),
        error => ReadError::Store {
            offset: range.start,
            len: range.end.saturating_sub(range.start),
            kind: error.kind(),
            message: crate::causes::Causes(&error).to_string(),
        },
    }
}

#[cfg(test)]
mod tests;
