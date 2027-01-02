//! Opening a database (SPEC §4.5.1 "Recovery", §8.6; ROADMAP 6.6.1, 6.6.5).
//!
//! The open sequence, the same for the writer ([`Database`]) and a read-only open ([`super::ReadOnlyDatabase`]):
//! 1. The container's recovery (SPEC §4.5.1): header, active superblock slot, the frames of `wal_start..log_end`,
//!    the scan from `log_end`. [`Container`] does it before anything here runs.
//! 2. The committed manifest: its frame, decoded, checked against the slot and the local layout (ROADMAP 6.3.7).
//! 3. Each collection's segments and tombstone sidecars, opened through the container's objects and checked against
//!    their manifest entries, and an empty memtable per collection.
//! 4. The WAL chunks from `wal_start` on, replayed in log order into the memtables (SPEC §8.2.1). A read-only open
//!    stops at a Manifest after `log_end` only when a fresh superblock read names that frame as the committed
//!    manifest (a writer committed during the scan, SPEC §8.6). One the slot still leaves after `log_end` is a cut
//!    commit's: both opens replay the WAL after it. The writer then commits once, flushing nothing, if a Manifest
//!    is still after `log_end`, so the WAL it logs next is never behind it (ROADMAP 6.6.9).
//! 5. Ready: the first snapshot shows the segments and the replayed memtables.
//!
//! Nothing before step 4 writes but the container's tail repair, and replay writes only to memtables, except that
//! the writer flushes a replayed memtable that reaches its size threshold or runs out of docids, as a write would (ROADMAP 6.6.5): one
//! collection's unflushed record holds `wal_start` back for every collection (SPEC §8.2.1), so a backlog can exceed
//! a memtable. Such a commit keeps `wal_start` at the chunk being replayed, since its later records are not in a
//! memtable yet; a crash after it replays that chunk again, which is harmless (replay is idempotent, SPEC §8.2.1).
//! So an open that is interrupted and repeated reaches the same documents.
//!
//! An open that skips analysis (a [`super::CompactOnlyDatabase`] or a [`super::MarkOnlyDatabase`], ADR-0068,
//! ADR-0069) first pre-scans the chunks step 4 replays, decoding without applying ([`refuse_pending_skipped`],
//! ROADMAP 10.4.8): a pending record (SPEC §8.6) of a collection whose analysis it skips refuses the open before
//! step 4 writes anything. So its replay only ever holds records of the other collections.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use persia_format::frame::{FRAME_HEADER_LEN, FrameKind};
use persia_format::superblock::Superblock;
use persia_storage::container::{self, Container, ContainerFile, FrameRef, Mode};

use super::commit_log::CommitLog;
use super::objects::CommittedObjects;
use super::read_only::{Analysis, SkippedAnalysis, skip_unregistered};
use super::{
    Collection, ContainerObjects, Database, DatabaseError, DatabaseOptions, DatabaseWriter,
    LiveSegment, Structural, check_analyzers, objects, open_ranged, open_source,
};
use crate::manifest::{
    CollectionEntry, Layout, Location, MAX_MANIFEST_LEN, Manifest, ManifestDiff, SegmentEntry,
};
use crate::memtable::{Memtable, MemtableError};
use crate::schema::CollectionSchema;
use crate::segment::{BlockCache, FIRST_READ_LEN, SegmentError};
use crate::tombstone::TombstoneSidecar;
use crate::wal::{MAX_CHUNK_LEN, ReplayError, WalRecord, WalWriter, apply, decode, decode_chunk};

impl<F: ContainerFile + Sync + 'static> Database<F> {
    /// Steps 2 to 5 of the open sequence (module docs) on a container opened read-write.
    pub(super) fn recover(
        container: Container<F>,
        options: DatabaseOptions,
    ) -> Result<Self, DatabaseError> {
        Self::recover_as(container, options, Analysis::Required)
    }

    /// The open of a [`super::CompactOnlyDatabase`] and of a [`super::MarkOnlyDatabase`] (ADR-0068, ADR-0069): the
    /// writer's open of a read-write `container`, with a no-token stand-in for each `text` field's analyzer that
    /// `options.registry` lacks ([`Analysis::SkipUnregistered`]), refused (`AnalysisSkipped`) by its pre-scan when the
    /// WAL holds a pending record (SPEC §8.6) of such a field's collection ([`refuse_pending_skipped`], ROADMAP
    /// 10.4.8), and, as a backstop, by the flush planning for any flush of a memtable that indexed one. One function,
    /// so both handles refuse exactly alike.
    ///
    /// # Errors
    /// [`DatabaseError::Container`] with [`container::Error::ReadOnly`] for a container opened read-only; otherwise as
    /// [`Database::recover_as`].
    pub(super) fn open_skipping_analysis(
        container: Container<F>,
        options: DatabaseOptions,
    ) -> Result<Self, DatabaseError> {
        if container.mode() != Mode::ReadWrite {
            return Err(container::Error::ReadOnly {
                reason: container::ReadOnlyReason::OpenedReadOnly,
            }
            .into());
        }
        Self::recover_as(container, options, Analysis::SkipUnregistered)
    }

    /// [`Database::recover`]; with [`Analysis::SkipUnregistered`] (a [`super::CompactOnlyDatabase`] or a
    /// [`super::MarkOnlyDatabase`], through [`Database::open_skipping_analysis`]; ADR-0068, ADR-0069), a `text` field
    /// whose analyzer the registry lacks gets the no-token stand-in of a read-only open, and is recorded before the
    /// replay; the pre-scan ([`refuse_pending_skipped`]) then refuses the open, before anything is replayed or
    /// written, if the WAL holds a record of its collection, and the flush planning refuses any commit that would
    /// flush its collection ([`Database::plan_flushes`], a backstop).
    pub(super) fn recover_as(
        container: Container<F>,
        options: DatabaseOptions,
        analysis: Analysis,
    ) -> Result<Self, DatabaseError> {
        let mut options = options.with_builtins();
        let block_cache = options.cache();
        let mut skipped = Vec::new();
        let (manifest, collections) = load(&container, &block_cache, |name, schema| {
            if analysis == Analysis::SkipUnregistered {
                skip_unregistered(name, schema, &mut options.registry, &mut skipped)?;
            }
            check_analyzers(name, schema, &options.registry)?;
            Ok(super::new_memtable(schema, &options)?)
        })?;
        let wal = WalWriter::resume(container, BTreeMap::new())
            .with_chunk_target(options.wal_chunk_target);
        let mut db = Self::assemble(wal, manifest, collections, options, block_cache);
        db.skipped = skipped;
        // Before the replay: a refused open takes no segment id, flushes nothing and retires no cut commit (ROADMAP
        // 10.4.8). Without a skipped field there is nothing to look for, and the open is the writer's, unchanged.
        refuse_pending_skipped(
            db.wal.log(),
            db.manifest.seq(),
            &db.collections,
            &db.skipped,
        )?;
        db.replay()?;
        db.retire_uncommitted_manifest()?;
        db.replayed_now();
        Ok(db)
    }

    /// Step 4's end, for the writer: a Manifest frame still after `log_end` (no replay-time flush committed past it)
    /// is a commit cut before its superblock slot (SPEC §4.5). A read-only open stops its replay at it ([`wal_chunks`]),
    /// so it would not see what this writer logs next. So the writer commits at once, flushing nothing, before it
    /// accepts writes: `log_end` moves past the Manifest, which no replay consults again (SPEC §8.6). That commit
    /// takes `wal_start` as any commit does (SPEC §8.2.1): every replayed record stays needed.
    fn retire_uncommitted_manifest(&mut self) -> Result<(), DatabaseError> {
        let container = self.wal.log();
        let log_end = container.superblock().log_end;
        let found = container
            .frames()
            .iter()
            .any(|f| f.kind == FrameKind::Manifest && f.offset >= log_end);
        if found {
            self.commit_guarded(Vec::new(), ManifestDiff::default(), Structural::None)?;
        }
        Ok(())
    }

    /// Step 4: replays every chunk from `wal_start` that belongs to the loaded snapshot into the memtables,
    /// flushing as a write would.
    fn replay(&mut self) -> Result<(), DatabaseError> {
        let seq = self.manifest.seq();
        for chunk in wal_chunks(self.wal.log(), seq, true)? {
            let chunk = chunk.offset;
            let frame = self
                .wal
                .log()
                .read_frame_source(chunk, MAX_CHUNK_LEN)
                .map_err(ReplayError::from)?;
            self.replaying = Some(chunk);
            let replayed = for_each_record(chunk, &frame.payload, |offset, record| {
                self.replay_record(chunk, offset, record)
            });
            self.replaying = None;
            replayed?;
        }
        Ok(())
    }
}

impl<L: CommitLog> DatabaseWriter<L> {
    /// Replayed operations count as written at the open: their age is not logged (SPEC §8.2).
    pub(super) fn replayed_now(&mut self) {
        let now = self.options.clock.now();
        for c in self.collections.values_mut() {
            if !c.memtable.is_empty() {
                c.first_write = Some(now);
                c.last_write = Some(now);
            }
        }
    }

    /// Applies one replayed record (ROADMAP 6.6.5): first commits if its memtable reached the size threshold, and
    /// commits and applies it again if the memtable has no room left for it (no docid, operation or id left).
    pub(super) fn replay_record(
        &mut self,
        chunk: u64,
        offset: u64,
        record: &WalRecord<'_>,
    ) -> Result<(), DatabaseError> {
        let name = record.collection();
        let unknown = || ReplayError::UnknownCollection {
            chunk,
            offset,
            collection: name.to_owned(),
        };
        if !self.collections.contains_key(name) {
            return Err(unknown().into());
        }
        self.flush_if_full(name)?;
        let c = self.collections.get_mut(name).ok_or_else(unknown)?;
        match apply(&mut c.memtable, chunk, offset, record) {
            Err(ReplayError::Memtable { error, .. })
                if is_capacity(&error) && !c.memtable.is_empty() =>
            {
                self.commit()?;
                let c = self.collections.get_mut(name).ok_or_else(unknown)?;
                apply(&mut c.memtable, chunk, offset, record)?;
            }
            other => other?,
        }
        self.wal.replayed(name, chunk);
        Ok(())
    }
}

/// The pre-scan of an open that skips analysis (ROADMAP 10.4.8, ADR-0068 and ADR-0069 amendments, SPEC §8.6): refuses
/// it with [`DatabaseError::AnalysisSkipped`] when the WAL from `wal_start` holds a **pending record** of a collection
/// with a field in `skipped`: a record of that collection that decodes (with its collection's schema, as the replay
/// decodes it) before the first record that does not. It reads every chunk the replay reads ([`wal_chunks`], a
/// writer's: those after a cut commit's Manifest included) once, decoding and never applying, so it writes nothing and
/// runs before any replay-time flush, segment id or retiring commit. A record that decodes but that a memtable would
/// reject does not stop it: the records after it count, which can only refuse more.
///
/// A chunk it cannot read (an I/O error, or a frame that does not decode: [`Stopped::Unread`]) fails the open at once,
/// whatever came before: the replay might read that chunk on a second try and apply what it holds. A record it cannot
/// decode ([`Stopped::Undecoded`]: corrupt or newer bytes, a collection the manifest lacks) gives the replay's error
/// for those bytes ([`decode`], [`for_each_record`]), which reading again does not change. After a pending record that
/// fails the open at once, before anything is written: the writer's open, which has the analyzer, fails on the same
/// bytes, so retrying there would not help. With no pending record before it, nothing is refused and the replay runs
/// as in any writer's open, failing on it as before.
///
/// The collection named is the first of `skipped` (collection, then field order) with a pending record, as the flush
/// guard ([`Database::check_no_skipped_flush`]) names it.
fn refuse_pending_skipped<F: ContainerFile>(
    container: &Container<F>,
    seq: u64,
    collections: &BTreeMap<String, Collection>,
    skipped: &[SkippedAnalysis],
) -> Result<(), DatabaseError> {
    if skipped.is_empty() {
        return Ok(());
    }
    let mut pending = BTreeSet::new();
    let scanned = scan_wal(container, seq, collections, |name| {
        if !pending.contains(name) && skipped.iter().any(|s| s.collection == name) {
            pending.insert(name.to_owned());
        }
    });
    match scanned {
        Err(Stopped::Unread(e)) => return Err(*e),
        Err(Stopped::Undecoded(e)) if !pending.is_empty() => return Err(*e),
        Ok(()) | Err(Stopped::Undecoded(_)) => {}
    }
    if pending.is_empty() {
        return Ok(());
    }
    let s = skipped
        .iter()
        .find(|s| pending.contains(&s.collection))
        .ok_or(DatabaseError::Internal {
            what: "a pending record of a collection without a skipped field",
        })?;
    Err(DatabaseError::AnalysisSkipped {
        collection: s.collection.clone(),
        field: s.field.clone(),
        analyzer: s.analyzer.clone(),
    })
}

/// Why [`scan_wal`] stopped short.
#[derive(Debug)]
enum Stopped {
    /// The chunks could not be listed or one could not be read: maybe transient, so it fails the open whatever came
    /// before.
    Unread(Box<DatabaseError>),
    /// A record does not decode: the replay's error for bytes that reading again does not change.
    Undecoded(Box<DatabaseError>),
}

/// Decodes every record of the chunks the writer's replay reads, in log order, as it decodes them, applying none, and
/// calls `decoded` with the collection of each that decodes. Stops at the first chunk it cannot read or record it
/// cannot decode, with the replay's error for it.
fn scan_wal<F: ContainerFile>(
    container: &Container<F>,
    seq: u64,
    collections: &BTreeMap<String, Collection>,
    mut decoded: impl FnMut(&str),
) -> Result<(), Stopped> {
    for chunk in wal_chunks(container, seq, true).map_err(|e| Stopped::Unread(Box::new(e)))? {
        let chunk = chunk.offset;
        let frame = container
            .read_frame_source(chunk, MAX_CHUNK_LEN)
            .map_err(|e| Stopped::Unread(Box::new(ReplayError::from(e).into())))?;
        for_each_record(chunk, &frame.payload, |offset, record| {
            let name = record.collection();
            let c = collections
                .get(name)
                .ok_or_else(|| ReplayError::UnknownCollection {
                    chunk,
                    offset,
                    collection: name.to_owned(),
                })?;
            decode(c.memtable.schema(), chunk, offset, record)?;
            decoded(name);
            Ok(())
        })
        .map_err(|e| Stopped::Undecoded(Box::new(e)))?;
    }
    Ok(())
}

/// Whether a memtable rejected an operation only because it is full: an empty one would take it.
fn is_capacity(error: &MemtableError) -> bool {
    matches!(
        error,
        MemtableError::Segment(SegmentError::Full { .. } | SegmentError::TooLarge { .. })
    )
}

/// Steps 2 and 3 of the open sequence (module docs): the committed manifest, and each collection with its segments
/// open, reading through `cache` (SPEC §10.6), and an empty memtable from `memtable`, which gets the collection's name
/// and schema. It runs for every collection before any segment is opened, so an analyzer the registry lacks fails the
/// open before any segment is read (SPEC §6.2.2, ADR-0059 item 5), whichever collection names it.
pub(super) fn load<F: ContainerFile + Sync + 'static>(
    container: &Container<F>,
    cache: &Arc<BlockCache>,
    memtable: impl FnMut(&str, &CollectionSchema) -> Result<Memtable, DatabaseError>,
) -> Result<(Manifest, BTreeMap<String, Collection>), DatabaseError> {
    super::unicode_tables::report_once();
    let manifest = read_manifest(container)?;
    let objects = ContainerObjects::new(container, &manifest);
    let collections = load_collections(&manifest, &objects, cache, memtable, || {
        advise_segments(container, &manifest);
    })?;
    Ok((manifest, collections))
}

/// Step 3 for [`load`] and for an object store's reader: each collection of `manifest`, its segments read from `objects`.
/// `checked` runs once every collection has its memtable, before the first segment is opened.
pub(super) fn load_collections<O: CommittedObjects>(
    manifest: &Manifest,
    objects: &O,
    cache: &Arc<BlockCache>,
    mut memtable: impl FnMut(&str, &CollectionSchema) -> Result<Memtable, DatabaseError>,
    checked: impl FnOnce(),
) -> Result<BTreeMap<String, Collection>, DatabaseError> {
    let mut memtables = Vec::with_capacity(manifest.collections().len());
    for entry in manifest.collections() {
        let schema = Arc::new(entry.schema().clone());
        memtables.push((memtable(entry.name(), &schema)?, schema));
    }
    checked();
    let mut collections = BTreeMap::new();
    for (entry, (memtable, schema)) in manifest.collections().zip(memtables) {
        let name = entry.name();
        let mut segments = Vec::with_capacity(entry.segments().len());
        for segment in entry.segments() {
            segments.push(open_segment(objects, name, segment, &schema, cache)?);
        }
        // Fresh counters: an open starts them at zero, and so does a read-only handle's full reload, which runs
        // this too and keeps no count of the state it replaces (ROADMAP 11.4.8).
        let collection = Collection::new(schema, segments, memtable);
        collections.insert(name.to_owned(), collection);
    }
    Ok(collections)
}

/// Asks for the frame header and the footer tail of every segment `manifest` lists, before the first is opened (SPEC
/// §10.6, ROADMAP 15.2.49, ADR-0073 amended): an open reads them one segment after another, each read waiting for the
/// disk, and it knows where all of them are once the manifest is read. Each segment then asks for its own tables and
/// raw sections when its footer is read ([`crate::segment::Segment::open_ranged`]). Hints: nothing is read here, and a
/// location that is no frame of this container asks for nothing and is reported by the open of its segment.
fn advise_segments<F: ContainerFile>(container: &Container<F>, manifest: &Manifest) {
    let header = u64::try_from(FRAME_HEADER_LEN).unwrap_or(0);
    for segment in manifest.collections().flat_map(CollectionEntry::segments) {
        let Location::Frame { offset, .. } = segment.location else {
            continue;
        };
        container.advise_read(offset, header);
        // The footer is at the payload's end; the open's first read of it is the payload's last bytes.
        let tail = segment.size.min(FIRST_READ_LEN);
        let payload_end = offset.saturating_add(header).saturating_add(segment.size);
        container.advise_read(payload_end.saturating_sub(tail), tail);
    }
}

/// Step 2 of the open sequence (module docs): the manifest `container`'s superblock commits (empty at `seq` 0),
/// decoded and checked against the slot and the local layout (ROADMAP 6.3.7). A refresh reads the next one with it.
pub(super) fn read_manifest<F: ContainerFile>(
    container: &Container<F>,
) -> Result<Manifest, DatabaseError> {
    let sb = *container.superblock();
    let manifest = if sb.seq == 0 {
        // Created, but the first commit did not complete.
        Manifest::empty()
    } else {
        let frame = container.read_frame_source(sb.manifest_off, MAX_MANIFEST_LEN)?;
        let manifest = Manifest::decode(&frame.payload)?;
        check_slot(&manifest, &sb)?;
        manifest
    };
    manifest.check_layout(Layout::Container)?;
    Ok(manifest)
}

/// The `WalChunk` frames to replay onto the manifest loaded at `loaded_seq`, in log order (SPEC
/// §8.6): every `WalChunk` from the committed `wal_start` on, including those recovery found after `log_end`.
///
/// A read-only open (`writer` false) holds no lock, so a writer may commit while the tail is scanned. It stops at
/// the first Manifest frame after the loaded `log_end` whose `seq` is greater than `loaded_seq` and which a fresh
/// superblock read names as the committed manifest ([`committed_manifest`]). The WAL logged after that Manifest (a
/// collection it creates, then a put) is the next snapshot's: replaying it onto the loaded manifest fails with
/// [`ReplayError::UnknownCollection`] or mixes two commits. Frames before that Manifest were logged against the
/// loaded snapshot and are replayed.
///
/// A Manifest the fresh slot still leaves after `log_end` was cut before its superblock write (SPEC §4.5). It never
/// took effect, so the WAL after it belongs to the loaded snapshot — including records a later writer acknowledged
/// there before this fix retired such Manifests (ROADMAP 6.6.9). Stopping would drop them. A slot that names a
/// later Manifest has covered this frame; the WAL up to that later one still belongs to the loaded snapshot.
///
/// A writer holds the lock, so no commit races its scan: a Manifest after `log_end` is one a crash cut before its
/// superblock slot, and every frame after it was logged by a later writer that loaded the same manifest. So the
/// writer replays them all, then retires that Manifest (`Database::retire_uncommitted_manifest`).
pub(super) fn wal_chunks<F: ContainerFile>(
    container: &Container<F>,
    loaded_seq: u64,
    writer: bool,
) -> Result<Vec<FrameRef>, DatabaseError> {
    let log_end = container.superblock().log_end;
    let mut chunks = Vec::new();
    for frame in container.frames() {
        if !writer && frame.offset >= log_end && frame.kind == FrameKind::Manifest {
            let source = container.read_frame_source(frame.offset, MAX_MANIFEST_LEN)?;
            let seq = Manifest::decode(&source.payload)?.seq();
            if seq > loaded_seq && committed_manifest(container, frame.offset)? {
                break;
            }
        }
        if frame.kind == FrameKind::WalChunk {
            chunks.push(*frame);
        }
    }
    Ok(chunks)
}

/// Whether the Manifest frame at `offset` is the one a fresh superblock read commits (SPEC §8.6).
///
/// False when the slot still leaves it after `log_end` (a cut commit) or names a later Manifest that merely covers
/// it. Replay then continues. True when the slot's `manifest_off` is this frame: the WAL after it is the next
/// snapshot's, and a read-only open must not apply it to the manifest it loaded.
fn committed_manifest<F: ContainerFile>(
    container: &Container<F>,
    offset: u64,
) -> Result<bool, DatabaseError> {
    let fresh = container.reread_superblock()?;
    Ok(offset < fresh.log_end && fresh.manifest_off == offset)
}

/// Calls `f` with each record of the chunk at position `chunk`, and the record's offset in it, in order; returns how
/// many it applied. Stops at the first invalid record (SPEC §8.2.1) or error of `f`.
pub(super) fn for_each_record(
    chunk: u64,
    bytes: &[u8],
    mut f: impl FnMut(u64, &WalRecord<'_>) -> Result<(), DatabaseError>,
) -> Result<u64, DatabaseError> {
    let at_chunk = |error| ReplayError::Chunk { chunk, error };
    let mut records = decode_chunk(bytes).map_err(at_chunk)?;
    let mut applied = 0u64;
    loop {
        let offset = records.offset();
        let Some(record) = records.next() else {
            return Ok(applied);
        };
        f(offset, &record.map_err(at_chunk)?)?;
        applied = applied.saturating_add(1);
    }
}

/// The manifest's `seq`, `fence_token` and `wal_start` equal those of the slot that commits it (SPEC §8.7,
/// ROADMAP 6.3.7).
fn check_slot(manifest: &Manifest, sb: &Superblock) -> Result<(), DatabaseError> {
    let fields = [
        ("seq", manifest.seq(), sb.seq),
        ("fence_token", manifest.fence_token(), sb.fence_token),
        ("wal_start", manifest.wal_start(), sb.wal_start),
    ];
    for (field, manifest, superblock) in fields {
        if manifest != superblock {
            return Err(DatabaseError::SlotMismatch {
                field,
                manifest,
                superblock,
            });
        }
    }
    Ok(())
}

/// Opens a committed segment and its tombstone sidecar through `objects` (ROADMAP 6.3.6, 6.3.7), and
/// checks both against the manifest entry. The segment reads its blocks through `cache`. Its frame is read by ranges,
/// its header checked against the entry (SPEC §8.7.1, ADR-0073); a file without a second handle reads it whole, its
/// frame CRC included. The sidecar is read whole, its frame validated.
pub(super) fn open_segment<O: CommittedObjects>(
    objects: &O,
    collection: &str,
    entry: &SegmentEntry,
    schema: &CollectionSchema,
    cache: &Arc<BlockCache>,
) -> Result<LiveSegment, DatabaseError> {
    let key = persia_storage::Key::new(objects::segment_key(collection, entry.id))
        .map_err(persia_storage::Error::from)?;
    let segment = match objects.open_ranges(&key, entry)? {
        Some(ranges) => open_ranged(ranges, collection, entry, schema, cache)?,
        None => open_source(
            objects.read_segment(&key, entry)?,
            collection,
            entry,
            schema,
            cache,
        )?,
    };
    let deleted = match entry.tombstones {
        None => None,
        Some(t) => {
            let key = objects::sidecar_key(collection, entry.id, t.version);
            let key = persia_storage::Key::new(key).map_err(persia_storage::Error::from)?;
            let sidecar = read_sidecar(&objects.read_sidecar(&key)?, collection, entry)?;
            let tombstones = segment
                .tombstones(sidecar.into_deleted())
                .map_err(|source| DatabaseError::OpenSegment {
                    collection: collection.to_owned(),
                    id: entry.id,
                    source,
                })?;
            Some((t.version, Arc::new(tombstones)))
        }
    };
    Ok(LiveSegment::new(segment, deleted))
}

/// Decodes the tombstone sidecar of the segment `entry` describes and checks it against the entry (SPEC §8.3).
fn read_sidecar(
    bytes: &[u8],
    collection: &str,
    entry: &SegmentEntry,
) -> Result<TombstoneSidecar, DatabaseError> {
    let sidecar = TombstoneSidecar::decode(bytes).map_err(|source| DatabaseError::Sidecar {
        collection: collection.to_owned(),
        id: entry.id,
        source,
    })?;
    let mismatch = |field| DatabaseError::SidecarMismatch {
        collection: collection.to_owned(),
        id: entry.id,
        field,
    };
    let Some(t) = entry.tombstones else {
        return Err(DatabaseError::Internal {
            what: "a sidecar read for a segment without one",
        });
    };
    if sidecar.segment_id() != entry.id {
        return Err(mismatch("segment_id"));
    }
    if sidecar.version() != t.version {
        return Err(mismatch("version"));
    }
    if sidecar.doc_count() != entry.doc_count {
        return Err(mismatch("doc_count"));
    }
    if sidecar.deleted_count() != t.deleted {
        return Err(mismatch("deleted"));
    }
    Ok(sidecar)
}

#[cfg(test)]
mod tests;
