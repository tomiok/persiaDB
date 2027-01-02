//! Where the writer's commits go: the one thing that differs between a database in a container and one in an object
//! store. What a commit holds and in which order it is written is the same for both (SPEC §4.5, §10.4).

use bytes::Bytes;
use persia_format::block::Compression;
use persia_format::frame::FrameKind;
use persia_storage::container::{self, Commit, Container, ContainerFile, FrameRef};
use roaring::RoaringBitmap;

use super::{DatabaseError, DatabaseWriter, Location, Manifest, SegmentId};
use crate::tombstone::{SidecarError, TombstoneSidecar};
use crate::wal::{Durability, WalLog, WalWriteError};

/// A log that a [`DatabaseWriter`] also commits to.
pub trait CommitLog: WalLog + Sized {
    /// `error` as the database reports it.
    fn wal_error(error: WalWriteError<Self::Error>) -> DatabaseError;

    /// Whether no earlier write failed without a call to report it. Asked first by every operation.
    ///
    /// # Errors
    /// That failure, once; after it [`DatabaseError::Poisoned`].
    fn usable(&self) -> Result<(), DatabaseError> {
        Ok(())
    }

    /// Whether the writer may still write. Asked before anything is logged or planned, so a refusal changes nothing.
    ///
    /// # Errors
    /// Why it may not.
    fn check(&self) -> Result<(), DatabaseError>;

    /// [`Self::check`] for an operation of `durability`.
    ///
    /// # Errors
    /// As [`Self::check`].
    fn check_write(&self, durability: Durability) -> Result<(), DatabaseError>;

    /// Whether an earlier failure of the log itself ended its writes.
    fn is_poisoned(&self) -> bool;

    /// Writes segment `id` of `collection`. Not durable until [`Self::sync_objects`].
    ///
    /// # Errors
    /// As the log's writes fail.
    fn write_segment(
        &mut self,
        collection: &str,
        id: SegmentId,
        bytes: &Bytes,
    ) -> Result<Location, DatabaseError>;

    /// Writes `sidecar`, encoded as `bytes`, of a segment of `collection`, as [`Self::write_segment`] does.
    ///
    /// # Errors
    /// As the log's writes fail.
    fn write_sidecar(
        &mut self,
        collection: &str,
        sidecar: &TombstoneSidecar,
        bytes: &Bytes,
    ) -> Result<Location, DatabaseError>;

    /// The version of the sidecar that follows version `current` (0 for none); `None` when none is left.
    fn next_sidecar(&mut self, current: u64) -> Option<u64>;

    /// Checks that `sidecar` may follow version `current`, which deletes `deleted` (SPEC §8.3, §8.7.2).
    ///
    /// # Errors
    /// The first rule broken.
    fn check_follows(
        sidecar: &TombstoneSidecar,
        current: u64,
        deleted: &RoaringBitmap,
    ) -> Result<(), SidecarError>;

    /// Makes every object written so far durable.
    ///
    /// # Errors
    /// As the log's writes fail.
    fn sync_objects(&mut self) -> Result<(), DatabaseError>;

    /// Commits `manifest`, encoded as `bytes`, whose objects are durable: once this returns it is the newest.
    ///
    /// # Errors
    /// The commit may have happened all the same.
    fn commit_manifest(&mut self, manifest: &Manifest, bytes: Bytes) -> Result<(), DatabaseError>;

    /// What a merge step does once the merges are committed.
    ///
    /// # Errors
    /// Only what poisoned the database.
    fn after_merges(db: &mut DatabaseWriter<Self>) -> Result<(), DatabaseError> {
        let _ = db;
        Ok(())
    }
}

impl<F: ContainerFile + Sync + 'static> CommitLog for Container<F> {
    fn wal_error(error: WalWriteError<container::Error>) -> DatabaseError {
        error.into()
    }

    /// The file is where and as this writer left it (SPEC §4.5.3).
    fn check(&self) -> Result<(), DatabaseError> {
        Ok(self.check_unchanged()?)
    }

    /// Only an `Fsync` write promises anything about the file.
    fn check_write(&self, durability: Durability) -> Result<(), DatabaseError> {
        if durability == Durability::Fsync {
            self.check()?;
        }
        Ok(())
    }

    fn is_poisoned(&self) -> bool {
        Container::is_poisoned(self)
    }

    fn write_segment(
        &mut self,
        _: &str,
        _: SegmentId,
        bytes: &Bytes,
    ) -> Result<Location, DatabaseError> {
        Ok(located(self.append(
            FrameKind::Segment,
            bytes,
            Compression::None,
        )?))
    }

    fn write_sidecar(
        &mut self,
        _: &str,
        _: &TombstoneSidecar,
        bytes: &Bytes,
    ) -> Result<Location, DatabaseError> {
        Ok(located(self.append(
            FrameKind::TombstoneSidecar,
            bytes,
            Compression::None,
        )?))
    }

    fn next_sidecar(&mut self, current: u64) -> Option<u64> {
        current.checked_add(1)
    }

    fn check_follows(
        sidecar: &TombstoneSidecar,
        current: u64,
        deleted: &RoaringBitmap,
    ) -> Result<(), SidecarError> {
        sidecar.check_follows(current, deleted)
    }

    fn sync_objects(&mut self) -> Result<(), DatabaseError> {
        Ok(Container::sync(self)?)
    }

    /// The Manifest frame, then the superblock slot (SPEC §4.5 steps 2 and 3).
    fn commit_manifest(&mut self, manifest: &Manifest, bytes: Bytes) -> Result<(), DatabaseError> {
        let frame = self.append(FrameKind::Manifest, &bytes, Compression::None)?;
        self.commit(Commit {
            manifest: frame,
            wal_start: manifest.wal_start(),
            fence_token: manifest.fence_token(),
        })?;
        Ok(())
    }

    /// Merges are what leaves most frames dead; the inputs a merge in flight holds are kept (SPEC §4.6). A compaction
    /// that fails and leaves the database usable (before its rename, e.g. no room for the copy) is counted in
    /// [`compaction_stats`](DatabaseWriter::compaction_stats) and tried again later, not reported here.
    fn after_merges(db: &mut DatabaseWriter<Self>) -> Result<(), DatabaseError> {
        if db.options.compaction.automatic
            && let Err(e) = db.compact_if_due()
            && db.poisoned
        {
            return Err(e);
        }
        Ok(())
    }
}

fn located(frame: FrameRef) -> Location {
    Location::Frame {
        offset: frame.offset,
        len: frame.len,
    }
}
