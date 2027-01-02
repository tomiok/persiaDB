//! Container compaction driven by the writer (SPEC §4.6, ROADMAP 6.5.8).
//!
//! The container copies frames without reading them; the writer says which ones are live below `wal_start` (the
//! frames its manifest lists, and the obsolete ones a reader may still read, SPEC §8.5) and builds the manifest of the
//! new file from where they moved (`Manifest::relocate`, SPEC §8.7.2). Once the new file is in place, everything the
//! writer holds that names a container offset follows it: the manifest, the WAL positions that hold `wal_start` back,
//! and the obsolete objects. An open segment held whole (in memory, or mapped from the old file, which stays valid,
//! SPEC §4.7) is unchanged; a live segment read by ranges (ADR-0073) is pointed at its frame in the new file, which
//! holds the same bytes, so the old file is released once nothing else reads it. Readers and merges in flight are not
//! disturbed: they hold the same segments.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use persia_format::block::Compression;
use persia_storage::container::{self, ContainerFile, Relocation, SpaceUsage};

use super::{Database, DatabaseError, Location, Manifest, snapshot_of};
use crate::manifest::SegmentId;

/// When a [`Database`] compacts its container on its own (SPEC §4.6, §14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionOptions {
    /// Whether [`Database::merge_step`] compacts when compaction is due ([`Database::compact_if_due`]).
    pub automatic: bool,
    /// Compaction is due when dead bytes reach this percentage of the file (SPEC §4.6, default 40) ...
    pub dead_space_percent: u8,
    /// ... and at least this many bytes (default 1 MiB), so a small file is not rewritten for a few dead frames.
    pub min_dead_bytes: u64,
}

impl CompactionOptions {
    /// The default `min_dead_bytes` (SPEC §14).
    pub const DEFAULT_MIN_DEAD_BYTES: u64 = 1 << 20;
}

impl Default for CompactionOptions {
    fn default() -> Self {
        Self {
            automatic: true,
            dead_space_percent: container::DEFAULT_DEAD_SPACE_PERCENT,
            min_dead_bytes: Self::DEFAULT_MIN_DEAD_BYTES,
        }
    }
}

/// How many compactions a database ran since it was opened, and how many failed ([`Database::compaction_stats`]). A
/// compaction [`Database::merge_step`] starts on its own and that fails before its rename does not fail the step (its
/// merges are committed): it is only counted here, and tried again at a later step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactionStats {
    /// Compactions that replaced the file.
    pub compacted: u64,
    /// Compactions that failed.
    pub failed: u64,
}

/// What a compaction did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compacted {
    /// The `seq` of the commit the new file holds (one above the one before).
    pub seq: u64,
    /// The space of the old file.
    pub before: SpaceUsage,
    /// The space of the new one.
    pub after: SpaceUsage,
}

/// Holds a [`Database`]'s automatic compaction back while it lives ([`Database::hold_compaction`]): a copy of the
/// container's committed state (a backup, SPEC §4.8) takes one, so that no compaction replaces the file until the
/// copy ends. It is released when dropped, from any thread, without the database.
#[derive(Debug)]
pub struct CompactionHold(Arc<AtomicUsize>);

impl Drop for CompactionHold {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl<F> Database<F> {
    /// Holds automatic compaction back until the returned hold is dropped (SPEC §4.6, §4.8): while any hold lives,
    /// [`Database::compact_if_due`] compacts nothing, so neither does [`Database::merge_step`]. An explicit
    /// [`Database::compact`] still runs: the caller asked for it.
    ///
    /// ```
    /// use persia_engine::db::{Database, DatabaseOptions};
    ///
    /// # let dir = tempfile::tempdir()?;
    /// let db = Database::create(dir.path().join("app.persia"), DatabaseOptions::default())?;
    /// let hold = db.hold_compaction();
    /// assert!(db.compaction_held());
    /// drop(hold);
    /// assert!(!db.compaction_held());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn hold_compaction(&self) -> CompactionHold {
        self.compaction_holds.fetch_add(1, Ordering::SeqCst);
        CompactionHold(Arc::clone(&self.compaction_holds))
    }

    /// Whether a [`CompactionHold`] lives.
    pub fn compaction_held(&self) -> bool {
        self.compaction_holds.load(Ordering::SeqCst) > 0
    }
}

impl<F: ContainerFile + Sync + 'static> Database<F> {
    /// Rewrites the container without its dead frames (SPEC §4.6): replaced segments, superseded sidecars, old
    /// manifests and consumed WAL chunks, and the obsolete segments and sidecars no reader holds any more
    /// ([`Database::obsolete`]; those stop being tracked). The new file is renamed over the old one, so the path names
    /// a complete database at every instant. It holds the same snapshot, committed with `seq + 1`; readers and
    /// merges in flight go on unaffected. Writes wait meanwhile, since this holds the writer.
    ///
    /// ```
    /// use std::sync::Arc;
    ///
    /// use persia_engine::db::{Database, DatabaseOptions};
    /// use persia_engine::document::Document;
    /// use persia_engine::schema::{FieldKind, SchemaBuilder};
    /// use persia_engine::wal::Durability;
    /// use persia_storage::container::Container;
    /// use persia_storage::vfs::sim::SimFs;
    ///
    /// let fs = Arc::new(SimFs::new());
    /// let container = Container::create_in(fs, "/app.persia")?;
    /// let mut db = Database::create_container(container, DatabaseOptions::default())?;
    /// db.create_collection(SchemaBuilder::new("items").field("n", FieldKind::I64 { stored: true }).build()?)?;
    /// for _ in 0..3 {
    ///     db.put("items", &Document::new("a"), Durability::Fsync)?; // replaces "a"
    ///     db.commit()?;
    /// }
    /// let done = db.compact()?;
    /// assert_eq!(done.after.dead(), 0);
    /// assert!(done.after.total < done.before.total);
    /// assert_eq!(db.snapshot().collection("items").and_then(|c| c.get("a").ok().flatten()).is_some(), true);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`DatabaseError::Poisoned`]; [`DatabaseError::Container`] if the container was not opened from a path, its file
    /// was changed from outside (SPEC §4.5.3), or the compaction fails. Before the rename, a failure leaves the old file
    /// and the database usable (a failed sync of the old file excepted, which poisons it, SPEC §4.5). A rename that reports
    /// an error poisons the database, unless the path is seen to name the old file still (SPEC §4.6). A failed directory sync
    /// after it
    /// ([`container::Error::CompactedNotDurable`]) leaves the database on the new file, poisoned.
    pub fn compact(&mut self) -> Result<Compacted, DatabaseError> {
        self.usable()?;
        // Before a copy is written that the rename would refuse.
        self.check_file()?;
        let result = self.compact_once();
        let n = if result.is_ok() {
            &mut self.compactions.compacted
        } else {
            &mut self.compactions.failed
        };
        *n = n.saturating_add(1);
        result
    }

    /// [`Database::compact`] before it is counted.
    fn compact_once(&mut self) -> Result<Compacted, DatabaseError> {
        let before = self.space_usage()?;
        let live = self.live_below_wal();
        let base = Arc::clone(&self.manifest);
        let mut built: Option<Result<Manifest, DatabaseError>> = None;
        let result = self.wal.log_mut().compact(
            &live,
            |relocation| {
                let next = relocated(&base, relocation).and_then(|m| {
                    let bytes = m.encode()?;
                    Ok((m, bytes))
                });
                match next {
                    Ok((m, bytes)) => {
                        built = Some(Ok(m));
                        Ok(bytes)
                    }
                    Err(e) => {
                        built = Some(Err(e));
                        Err(container::Error::InvalidInput(
                            "the relocated manifest cannot be built".into(),
                        ))
                    }
                }
            },
            Compression::None,
        );
        let (relocation, failure) = match result {
            Ok(relocation) => (relocation, None),
            Err(container::Error::CompactedNotDurable { relocation, source }) => {
                let again = relocation.clone();
                let e = container::Error::CompactedNotDurable { relocation, source };
                (again, Some(e))
            }
            // Nothing the writer holds moved: it is on the old file. A failed sync of that, or a rename that may have
            // happened, poisoned the container (SPEC §4.5, §4.6), and so the database.
            Err(e) => {
                if self.wal.log().is_poisoned() {
                    self.poisoned = true;
                }
                return Err(match built {
                    Some(Err(why)) => why,
                    _ => e.into(),
                });
            }
        };
        // From here the container is on the new file: everything that names an offset must follow it.
        let applied = self.follow(&relocation, built);
        if applied.is_err() || failure.is_some() {
            self.poisoned = true;
        }
        applied?;
        if let Some(e) = failure {
            return Err(e.into());
        }
        Ok(Compacted {
            seq: self.manifest.seq(),
            before,
            after: self.space_usage()?,
        })
    }

    /// How many compactions ran since the database was opened, and how many failed.
    pub fn compaction_stats(&self) -> CompactionStats {
        self.compactions
    }

    /// [`Database::compact`] if the container was opened from a path and its dead bytes reach both thresholds of
    /// [`CompactionOptions`]; returns what it did, `None` if it was not due, or a [`CompactionHold`] lives.
    ///
    /// # Errors
    /// As [`Database::compact`].
    pub fn compact_if_due(&mut self) -> Result<Option<Compacted>, DatabaseError> {
        self.usable()?;
        if self.wal.log().path().is_none() || self.compaction_held() {
            return Ok(None);
        }
        let usage = self.space_usage()?;
        let options = self.options.compaction;
        if usage.dead() < options.min_dead_bytes || !usage.is_due(options.dead_space_percent) {
            return Ok(None);
        }
        self.compact().map(Some)
    }

    /// Moves the writer's state to the new file: the relocated manifest the compaction committed, the WAL positions
    /// and the obsolete objects; then publishes the snapshot of the new manifest.
    fn follow(
        &mut self,
        relocation: &Relocation,
        built: Option<Result<Manifest, DatabaseError>>,
    ) -> Result<(), DatabaseError> {
        let Some(Ok(next)) = built else {
            return Err(DatabaseError::Internal {
                what: "a compaction committed without building its manifest",
            });
        };
        let sb = self.wal.log().superblock();
        if (next.seq(), next.wal_start(), next.fence_token())
            != (sb.seq, sb.wal_start, sb.fence_token)
        {
            return Err(DatabaseError::Internal {
                what: "a compaction's manifest disagrees with its superblock",
            });
        }
        let moved = |offset| relocation.get(offset).map(|f| f.offset);
        self.wal
            .relocate(moved)
            .map_err(|_| DatabaseError::Internal {
                what: "a compaction did not copy a WAL chunk still needed",
            })?;
        self.merges.obsolete.relocate(moved);
        self.manifest = Arc::new(next);
        self.publish(snapshot_of(&self.manifest, &self.collections));
        self.relocate_segments()?;
        Ok(())
    }

    /// Points every live segment read by ranges at its frame in the new file (ADR-0073): the compaction copied it
    /// unchanged, and a segment still reading the old file would keep it on disk after the rename. The new location's
    /// header is checked against the entry, as at an open. Segments only an older snapshot holds (obsolete ones, SPEC
    /// §8.5) keep reading the old file until they are dropped.
    fn relocate_segments(&self) -> Result<(), DatabaseError> {
        let objects = self.objects();
        for (name, collection) in &self.collections {
            let Some(entries) = self.manifest.collection(name) else {
                continue;
            };
            for live in &collection.segments {
                let segment = &live.segment;
                if !segment.is_ranged() {
                    continue;
                }
                let Some(entry) = entries.segment(SegmentId::new(segment.segment_id())) else {
                    continue;
                };
                let key = persia_storage::Key::new(super::objects::segment_key(name, entry.id))
                    .map_err(persia_storage::Error::from)?;
                // Best effort: a segment that cannot be pointed at the new file for a reason other than corruption
                // (an I/O error reading the header, no second handle) keeps reading the old one, which stays valid
                // (SPEC §4.7) and is released when the segment is. Only a new frame that disagrees with the manifest
                // is an error.
                match objects.segment_ranges(&key) {
                    Ok(Some(ranges)) => {
                        segment
                            .relocate(ranges)
                            .map_err(|source| DatabaseError::OpenSegment {
                                collection: name.clone(),
                                id: entry.id,
                                source,
                            })?;
                    }
                    Ok(None) => {}
                    Err(e) if e.is_corruption() => return Err(e.into()),
                    Err(e) => tracing::warn!(
                        collection = %name,
                        segment = %entry.id,
                        error = %crate::causes::Causes(&e),
                        "a segment keeps reading the file a compaction replaced"
                    ),
                }
            }
        }
        Ok(())
    }
}

impl<F: ContainerFile + Sync> Database<F> {
    /// The frames below `wal_start` a compaction must keep: those the manifest lists, and the obsolete ones a reader
    /// may still read (SPEC §4.6, §8.5). Frames from `wal_start` on are kept anyway.
    pub(super) fn live_below_wal(&self) -> Vec<Range<u64>> {
        let wal_start = self.wal.log().superblock().wal_start;
        let listed = self
            .manifest
            .collections()
            .flat_map(|c| c.segments().iter())
            .flat_map(|s| std::iter::once(s.location).chain(s.tombstones.map(|t| t.location)));
        let pinned = self
            .merges
            .obsolete
            .all()
            .filter(|(_, referenced)| *referenced)
            .map(|(o, _)| o.location);
        listed
            .chain(pinned)
            .filter_map(|location| match location {
                Location::Frame { offset, len } => Some(offset..offset.saturating_add(len)),
                Location::Object => None,
            })
            .filter(|r| r.end <= wal_start)
            .collect()
    }
}

/// The manifest of the compacted file (SPEC §8.7.2 "Relocation"): `base` with every frame location moved where
/// `relocation` copied it, and the `wal_start` the container decided before asking for it (SPEC §4.6 step 3), so the
/// manifest and the superblock slot cannot disagree.
fn relocated(base: &Manifest, relocation: &Relocation) -> Result<Manifest, DatabaseError> {
    let mut moves = BTreeMap::new();
    for segment in base.collections().flat_map(|c| c.segments().iter()) {
        let sidecar = segment.tombstones.map(|t| t.location);
        for location in std::iter::once(segment.location).chain(sidecar) {
            if let Location::Frame { offset, .. } = location {
                let to = relocation.get(offset).ok_or(DatabaseError::Internal {
                    what: "a compaction did not copy a frame the manifest lists",
                })?;
                moves.insert(offset, to.offset);
            }
        }
    }
    Ok(base.relocate(&moves, relocation.wal_start())?)
}
