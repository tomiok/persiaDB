//! The single-file container (SPEC §4): a header, two superblock slots and an append-only log of frames.
//!
//! [`Container::create`] writes a new container without ever replacing a file, [`Container::open`] recovers one
//! (SPEC §4.4, §8.6): it picks the active superblock, checks it against the file, validates the committed frames
//! from `wal_start`, and scans the frames after `log_end`, truncating a torn tail. A writer then
//! [`append`](Container::append)s frames, makes them durable with one [`sync`](Container::sync) per group, and
//! publishes them with [`commit`](Container::commit), which writes the inactive slot (SPEC §4.5).
//!
//! A read-write open holds an exclusive lock on the file (SPEC §8.4). Dropping the writer unlocks it before the
//! descriptor is closed: `flock` stays held after `close` while any duplicated or inherited descriptor is open
//! (a child between `fork` and `exec`). Any failed write or sync poisons the handle: what reached the disk is
//! unknown until the container is reopened ([`Error::Poisoned`]).

mod error;
pub mod file;
// A committed state copied out, and a backup written (ROADMAP 10.1.8, ADR-0067).
mod image;
mod mapped;
mod path;
mod ranges;
mod side;
pub mod sim;
mod stream;
mod tail;

use std::borrow::Cow;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use persia_format::block::Compression;
use persia_format::frame::{
    FRAME_HEADER_LEN, Frame, FrameHeader, FrameKind, ScanEnd, StreamScanner, encode_frame,
};
use persia_format::header::{Access, HEADER_LEN, Header, KNOWN_ROCOMPAT_FLAGS};
use persia_format::source::ByteSource;
use persia_format::superblock::{
    ActiveSuperblock, FIRST_FRAME_OFFSET, SLOTS_LEN, Slot, Superblock,
};
use persia_format::widen::u64_from_usize;
use persia_format::{Corruption, Reader, Writer};

use crate::vfs::Vfs;
pub use error::{Error, ErrorKind, ReadOnlyReason, Result};
pub use file::ContainerFile;
pub use image::{CommittedImage, write_backup_in};
pub use mapped::MapPermit;
pub use ranges::FrameRanges;
pub use stream::FrameWriter;
pub use tail::Repair;
use tail::TailContents;

/// How a container is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Takes the writer lock, truncates a torn tail, and allows writes.
    ReadWrite,
    /// Never writes, truncates or locks: the committed state as of the open, plus the valid frames after it.
    ReadOnly,
}

/// Where a frame is, and what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRef {
    /// Absolute offset of the frame.
    pub offset: u64,
    /// Total length of the frame (header, padded payload, trailer).
    pub len: u64,
    /// Its kind.
    pub kind: FrameKind,
    /// Its `frame_seq` (SPEC §4.4).
    pub frame_seq: u64,
}

impl FrameRef {
    /// The offset just past the frame.
    pub fn end(&self) -> u64 {
        // Fits: the frame was read from, or written to, a file.
        self.offset.saturating_add(self.len)
    }

    fn of_header(header: &FrameHeader) -> Self {
        Self {
            offset: header.offset(),
            len: header.total_len(),
            kind: header.kind(),
            frame_seq: header.frame_seq(),
        }
    }

    fn of(frame: &Frame<'_>) -> Self {
        Self {
            offset: frame.offset(),
            len: frame.total_len(),
            kind: frame.kind(),
            frame_seq: frame.frame_seq(),
        }
    }
}

/// A frame read back by [`Container::read_frame`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramePayload {
    /// Where the frame is.
    pub frame: FrameRef,
    /// The payload, decompressed if the frame was compressed.
    pub payload: Vec<u8>,
}

/// A frame read back by [`Container::read_frame_source`], sharing the mapping when it can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSource {
    /// Where the frame is.
    pub frame: FrameRef,
    /// The payload. Stored uncompressed: a slice of the mapping or of the read, at its absolute offset in the file.
    /// Compressed: the decompressed bytes, at offset 0, since they lie nowhere in the file.
    pub payload: ByteSource,
}

/// What a commit publishes (SPEC §4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Commit {
    /// The Manifest frame, appended through this handle or found by its recovery.
    pub manifest: FrameRef,
    /// The first WAL frame still needed: the start of a frame from the current `wal_start` on, or the end of the
    /// log. It never moves back.
    pub wal_start: u64,
    /// The writer's fencing token (SPEC §11.3); 0 for a local database.
    pub fence_token: u64,
}

/// What recovery found when the container was opened (SPEC §4.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    /// How the scan from the committed `log_end` ended.
    pub scan_end: ScanEnd,
    /// The file length before a read-write open truncated a torn tail or a corrupt one, if it did.
    pub truncated_from: Option<u64>,
    /// Where a read-write open copied the bytes after a corrupt scan before truncating them (ADR-0014), if it did.
    pub quarantined: Option<PathBuf>,
    /// After a scan that ended in corruption: whether what follows the stop is only zeros and frames with a lower
    /// `frame_seq` (ADR-0013), which can never be acknowledged data and which a read-write open truncates like a torn
    /// tail (SPEC §4.4). Checked by read-only opens too (reading only), so a verification agrees with a writer.
    pub stale_tail: bool,
}

/// An open container file (SPEC §4).
///
/// ```
/// use persia_format::block::Compression;
/// use persia_format::frame::FrameKind;
/// use persia_storage::container::{Commit, Container, Mode};
///
/// # let dir = tempfile::tempdir()?;
/// let path = dir.path().join("app.persia");
/// let mut c = Container::create(&path)?;
/// let wal = c.append(FrameKind::WalChunk, b"put doc 1", Compression::None)?;
/// c.sync()?; // step 1 of SPEC §4.5
/// let manifest = c.append(FrameKind::Manifest, b"manifest 1", Compression::None)?;
/// c.commit(Commit { manifest, wal_start: wal.offset, fence_token: 0 })?;
/// drop(c);
///
/// let c = Container::open(&path, Mode::ReadOnly)?;
/// assert_eq!(c.superblock().seq, 1);
/// let m = c.read_frame(c.superblock().manifest_off, 1 << 20)?;
/// assert_eq!(m.payload, b"manifest 1");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Container<F = File> {
    file: F,
    header: Header,
    mode: Mode,
    active: ActiveSuperblock,
    /// Where the next frame goes: the end of the valid frames.
    end: u64,
    next_frame_seq: u64,
    /// Every frame from the committed `wal_start` to `end`.
    frames: Vec<FrameRef>,
    /// Appends not yet synced.
    dirty: bool,
    poisoned: bool,
    recovery: Recovery,
    /// Where [`Container::create_in`] or [`Container::open_in`] found the file.
    location: Option<path::Location<F>>,
    /// Set by [`Container::enable_mapped_reads`].
    mapped: Option<Mapped<F>>,
    /// This handle took [`ContainerFile::try_lock`] on `file` (Unix). On Windows the lock is
    /// [`path::Location::lock`] beside the container, and `file` is not locked (SPEC §4.5.1).
    file_locked: bool,
    /// [`release_writer_lock`] for this `F`. Stored so [`Drop`] needs no trait bound: a `Drop` impl cannot
    /// require more than the struct does, and [`Container`] is generic over any file.
    unlock_file: fn(&F),
    /// The second handle on `file` that [`Container::committed_image`] hands out where locks belong to the process
    /// (`!locks_per_handle`, NFS-style): closing any descriptor of the file there drops the writer lock, so that one
    /// is opened once and closed only with this container, after the lock is released.
    kept_handle: std::sync::Mutex<Option<std::sync::Arc<F>>>,
    /// The second handle on `file` every [`FrameRanges`] of this container reads through ([`Container::frame_ranges`],
    /// ADR-0073): made at the first call, kept until the container drops, so no descriptor of the file closes before
    /// the container's own (ADR-0067).
    ranges_handle: std::sync::Mutex<Option<std::sync::Arc<F>>>,
}

/// Proof that a [`Container`] handle holds the container's writer lock ([`Container::writer_proof`]; SPEC §9.3,
/// ROADMAP 9.2.7, ADR-0053). Only a read-write container mints one, and it borrows that handle: the blob pack opens
/// read-write only with it, so two read-write packs of one database cannot exist. It is checked when the pack opens
/// and is not stored; the caller keeps the container alive at least as long as the pack.
#[derive(Debug, Clone, Copy)]
pub struct WriterProof<'a> {
    db_uuid: [u8; 16],
    _container: core::marker::PhantomData<&'a ()>,
}

impl WriterProof<'_> {
    /// The `db_uuid` of the container whose lock this proves: the one the pack's header must carry (SPEC §9.3).
    pub const fn db_uuid(&self) -> [u8; 16] {
        self.db_uuid
    }
}

/// Unlocks `file` on drop while `armed`. Close alone does not: `flock` / `LockFileEx` stay held until every
/// duplicated or inherited descriptor is closed (SPEC §4.5.1).
struct UnlockGuard<'a, F: ContainerFile> {
    file: &'a F,
    armed: bool,
}

impl<F: ContainerFile> Drop for UnlockGuard<'_, F> {
    fn drop(&mut self) {
        if self.armed {
            release_writer_lock(self.file);
        }
    }
}

/// Unlocks the file on drop unless [`UnlockOnDrop::take`] removed it first. Holds the Windows writer lock
/// (`<name>.persia.lock`) until it is stored on the container or the create/open fails.
struct UnlockOnDrop<F: ContainerFile> {
    file: Option<F>,
}

impl<F: ContainerFile> UnlockOnDrop<F> {
    fn new(file: Option<F>) -> Self {
        Self { file }
    }

    fn take(&mut self) -> Option<F> {
        self.file.take()
    }
}

impl<F: ContainerFile> Drop for UnlockOnDrop<F> {
    fn drop(&mut self) {
        if let Some(file) = self.file.as_ref() {
            release_writer_lock(file);
        }
    }
}

/// [`ContainerFile::unlock`], reported when it fails. [`Drop`] cannot return the error; closing the descriptor
/// afterwards still releases the lock when no duplicate remains, and a duplicate would keep it.
fn release_writer_lock<F: ContainerFile>(file: &F) {
    if let Err(err) = file.unlock() {
        let mut err_out = io::stderr().lock();
        let _written = io::Write::write_all(
            &mut err_out,
            format!("persia: releasing the writer lock failed: {err}\n").as_bytes(),
        );
    }
}

impl<F> Drop for Container<F> {
    fn drop(&mut self) {
        // The beside-file lock (Windows) and the lock on `file` (Unix) are different descriptors.
        if let Some(lock) = self.location.as_ref().and_then(|l| l.lock.as_ref()) {
            (self.unlock_file)(lock);
        }
        if self.file_locked {
            (self.unlock_file)(&self.file);
        }
    }
}

/// Mapped reads of the committed frames (SPEC §4.7, ADR-0017).
#[derive(Debug)]
struct Mapped<F> {
    /// Maps `12288..log_end` of a superblock the container read or committed on its file. A function pointer, so
    /// only `Container<File>` can set it while generic code (commit, compaction) can remap.
    map: fn(&F, &Superblock) -> io::Result<ByteSource>,
    /// The latest mapping of the current file, if mapping it succeeded. Frames it does not cover are read.
    window: Option<ByteSource>,
    /// Remaps that failed since mapped reads were enabled, each logged ([`Container::mapping_failures`]).
    failures: u64,
}

impl<F> Mapped<F> {
    fn new(map: fn(&F, &Superblock) -> io::Result<ByteSource>, window: ByteSource) -> Self {
        Self {
            map,
            window: Some(window),
            failures: 0,
        }
    }

    /// Remaps after a commit moved `log_end`. If that fails, the previous window stays: it is still valid for the
    /// frames it covers, and the newer ones are read.
    fn remap(&mut self, file: &F, sb: &Superblock) {
        if self.window.as_ref().map(ByteSource::end_offset) == Some(sb.log_end) {
            return;
        }
        match (self.map)(file, sb) {
            Ok(window) => self.window = Some(window),
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                tracing::warn!(
                    error = %e,
                    log_end = sb.log_end,
                    "container remap failed; frames past the previous mapping are read with pread"
                );
            }
        }
    }

    /// Maps the file a compaction moved the container to. The old window is dropped even if this fails: its
    /// offsets are those of the old file.
    fn moved_to(&mut self, file: &F, sb: &Superblock) {
        self.window = match (self.map)(file, sb) {
            Ok(window) => Some(window),
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                tracing::warn!(
                    error = %e,
                    "mapping the compacted container failed; every frame is read with pread"
                );
                None
            }
        };
    }
}

/// A random database id: 128 bits from the standard library's per-process hash keys, the time and the pid. Ids
/// tell databases apart (SPEC §4.2); they are not secrets.
fn new_db_uuid() -> [u8; 16] {
    let half = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u32(std::process::id());
        if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            h.write_u128(t.as_nanos());
        }
        h.finish().to_le_bytes()
    };
    let mut id = [0; 16];
    let (lo, hi) = id.split_at_mut(8);
    lo.copy_from_slice(&half(1));
    hi.copy_from_slice(&half(2));
    id
}

impl<F: ContainerFile> Container<F> {
    /// Writes a new container into `file`, which must be empty, and opens it read-write, taking the writer lock
    /// ([`ContainerFile::try_lock`]).
    ///
    /// Writes the header and both slots in the new-container state of SPEC §4.3, then syncs.
    ///
    /// # Errors
    /// [`Error::Locked`], [`Error::InvalidInput`] if `file` is not empty, or [`Error::Io`].
    pub fn create_on(file: F, db_uuid: [u8; 16]) -> Result<Self> {
        Self::create_locked_by(file, db_uuid, LockedBy::File)
    }

    /// [`Container::create_on`], taking the lock on `file` unless the caller holds one beside it.
    fn create_locked_by(file: F, db_uuid: [u8; 16], lock: LockedBy) -> Result<Self> {
        let file_locked = lock == LockedBy::File;
        if file_locked {
            take_lock(&file)?;
        }
        // Armed until the container below owns the lock: a failed header write must not leave it held by a
        // descriptor a `fork` inherited.
        let mut guard = UnlockGuard {
            file: &file,
            armed: file_locked,
        };
        let len = file.file_len().map_err(Error::io("stat"))?;
        if len != 0 {
            return Err(Error::InvalidInput(format!(
                "a container is created in an empty file, not one of {len} bytes"
            )));
        }
        let header = Header::new(db_uuid);
        let superblock = Superblock {
            log_end: FIRST_FRAME_OFFSET,
            wal_start: FIRST_FRAME_OFFSET,
            next_frame_seq: 1,
            ..Superblock::default()
        };
        let mut w = Writer::new();
        header.encode(&mut w)?;
        superblock.encode(&mut w)?;
        superblock.encode(&mut w)?;
        file.write_all_at(w.as_slice(), 0)
            .map_err(Error::io("write header"))?;
        file.sync_data().map_err(Error::io("sync"))?;
        guard.armed = false;
        drop(guard);
        Ok(Self {
            file,
            header,
            mode: Mode::ReadWrite,
            active: ActiveSuperblock {
                slot: Slot::A,
                superblock,
            },
            end: FIRST_FRAME_OFFSET,
            next_frame_seq: 1,
            frames: Vec::new(),
            dirty: false,
            poisoned: false,
            recovery: Recovery {
                scan_end: ScanEnd::Clean {
                    offset: FIRST_FRAME_OFFSET,
                },
                truncated_from: None,
                quarantined: None,
                stale_tail: false,
            },
            location: None,
            mapped: None,
            file_locked,
            unlock_file: release_writer_lock,
            kept_handle: std::sync::Mutex::new(None),
            ranges_handle: std::sync::Mutex::new(None),
        })
    }

    /// Opens the container in `file` and recovers it (SPEC §4.4, §8.6). [`Mode::ReadWrite`] takes the writer lock
    /// ([`ContainerFile::try_lock`]); [`Mode::ReadOnly`] takes none.
    ///
    /// 1. Validates the header (SPEC §4.2). Unknown `rocompat_flags` allow only [`Mode::ReadOnly`].
    /// 2. Picks the active superblock slot (SPEC §4.3) and checks its offsets against the file length.
    /// 3. Checks that `manifest_off` holds a Manifest frame of `manifest_len` bytes (after a commit).
    /// 4. Validates the committed frames of `wal_start..log_end`: valid, ending exactly at `log_end`, and one
    ///    `frame_seq` run ending at `next_frame_seq - 1` (ADR-0013).
    /// 5. Scans from `log_end`, expecting `frame_seq = next_frame_seq` there. A torn tail is truncated (read-write:
    ///    physically, then synced; read-only: logically).
    ///
    /// # Errors
    /// [`Error::Format`] for corruption up to `log_end` or an unsupported format or frame, [`Error::CorruptTail`]
    /// for a read-write open whose scan from `log_end` ends in corruption (ROADMAP 2.4.10), [`Error::Locked`],
    /// [`Error::ReadOnly`] for a read-write open of a container with unknown `rocompat_flags`, or [`Error::Io`].
    pub fn open_on(file: F, mode: Mode) -> Result<Self> {
        let file_locked = mode == Mode::ReadWrite;
        if file_locked {
            take_lock(&file)?;
        }
        Self::recover(file, mode, TailPolicy::default(), file_locked)
    }

    /// [`Container::open_on`] after the lock, if any, was taken.
    fn recover(file: F, mode: Mode, policy: TailPolicy<'_, F>, file_locked: bool) -> Result<Self> {
        // Until `file` moves into the container: a failed check must unlock, not only close.
        let mut guard = UnlockGuard {
            file: &file,
            armed: file_locked,
        };
        let prefix_len = file
            .file_len()
            .map_err(Error::io("stat"))?
            .min(FIRST_FRAME_OFFSET);
        let prefix = read_at(&file, 0, prefix_len)?;
        let mut r = Reader::new(&prefix);
        let header = Header::decode(&mut r)?;
        if mode == Mode::ReadWrite && header.access() == Access::ReadOnly {
            return Err(Error::ReadOnly {
                reason: ReadOnlyReason::UnknownRocompatFlags {
                    flags: header.rocompat_flags & !KNOWN_ROCOMPAT_FLAGS,
                },
            });
        }
        debug_assert_eq!(r.position(), HEADER_LEN);
        let active = Superblock::read_active(&mut r)?;
        debug_assert_eq!(r.position(), HEADER_LEN + SLOTS_LEN);
        // Taken after reading the slots: a read-only open holds no lock, and a writer may commit after any earlier
        // look at the length. A commit writes its frames before its slot (SPEC §4.5), so the file now holds them all.
        let file_len = file.file_len().map_err(Error::io("stat"))?;
        active.check_bounds(file_len)?;
        let sb = active.superblock;
        if sb.seq != 0 {
            check_manifest(&file, &sb)?;
        }
        let mut frames = committed_frames(&file, &sb)?;
        // The container owns the lock from here, including when `recover_tail` fails and drops it.
        guard.armed = false;
        drop(guard);
        let mut container = Self {
            file,
            header,
            mode,
            active,
            end: sb.log_end,
            next_frame_seq: sb.next_frame_seq,
            frames: Vec::new(),
            dirty: false,
            poisoned: false,
            recovery: Recovery {
                scan_end: ScanEnd::Clean { offset: sb.log_end },
                truncated_from: None,
                quarantined: None,
                stale_tail: false,
            },
            location: None,
            mapped: None,
            file_locked,
            unlock_file: release_writer_lock,
            kept_handle: std::sync::Mutex::new(None),
            ranges_handle: std::sync::Mutex::new(None),
        };
        container.recover_tail(file_len, &mut frames, &policy)?;
        container.frames = frames;
        Ok(container)
    }

    /// Scans from `log_end` to `file_len` (SPEC §4.4) and appends the valid frames to `frames`.
    fn recover_tail(
        &mut self,
        file_len: u64,
        frames: &mut Vec<FrameRef>,
        policy: &TailPolicy<'_, F>,
    ) -> Result<()> {
        let log_end = self.active.superblock.log_end;
        let committed = frames.len();
        let mut file_len = file_len;
        let mut rescans = 0;
        let (scanner, end) = loop {
            let scanner =
                StreamScanner::new(log_end, file_len).expect_frame_seq(self.next_frame_seq);
            match scan(&self.file, scanner, frames) {
                // A read-only open holds no lock: a writer's recovery may truncate a torn tail under the scan, never
                // below its `log_end` (SPEC §4.7), which is at least this one's, and append again at once. Scan again
                // up to the file's current end, shorter or longer. Each rescan needs another writer to crash and
                // recover during the scan, so a few always suffice; the cap makes the loop end regardless. An unchanged
                // length does not tell a real short read from a writer that truncated and appended back to the same
                // length, so it is rescanned too: a real short read fails again, and the cap returns its error.
                Err(Error::Io { op, source })
                    if self.mode == Mode::ReadOnly
                        && source.kind() == io::ErrorKind::UnexpectedEof =>
                {
                    let now = self.file.file_len().map_err(Error::io("stat"))?;
                    if now < log_end || rescans >= MAX_READ_ONLY_RESCANS {
                        return Err(Error::Io { op, source });
                    }
                    rescans = rescans.saturating_add(1);
                    frames.truncate(committed);
                    file_len = now;
                }
                done => break done?,
            }
        };
        self.next_frame_seq = scanner.next_frame_seq().unwrap_or(self.next_frame_seq);
        self.end = end.offset();
        match &end {
            ScanEnd::Clean { .. } => {}
            ScanEnd::TornTail { offset, .. } => {
                if self.mode == Mode::ReadWrite {
                    // Before anything is appended, so frames that followed `offset` can never reappear behind new
                    // ones (SPEC §4.4). Never below `log_end`, so mapped bytes stay valid (SPEC §4.7).
                    self.file
                        .set_len(*offset)
                        .map_err(Error::io("truncate torn tail"))?;
                    self.recovery.truncated_from = Some(file_len);
                }
            }
            ScanEnd::Corrupt { offset, error } => {
                if self.mode == Mode::ReadWrite {
                    self.repair_tail(*offset, error, file_len, policy)?;
                } else {
                    // The scan already recorded the stop. A writer may truncate this tail before the classify
                    // read (SPEC §4.4, §4.7): the bytes are gone, and that short read is not a failure of the
                    // open. Not knowing whether they were stale leaves `stale_tail` clear. Any other I/O error
                    // still fails the open.
                    self.recovery.stale_tail =
                        match tail::classify(&self.file, *offset, file_len, self.next_frame_seq) {
                            Ok(contents) => contents == TailContents::Discardable,
                            Err(Error::Io { source, .. })
                                if source.kind() == io::ErrorKind::UnexpectedEof =>
                            {
                                false
                            }
                            Err(other) => return Err(other),
                        };
                }
            }
            ScanEnd::Unsupported { error, .. } => return Err(Error::Format(error.clone())),
        }
        if self.mode == Mode::ReadWrite {
            // What the scan read may still be only in the page cache of a writer that died before syncing (frames,
            // a truncation, even the slot it chose). Make it durable before this handle builds on it: a commit
            // that covers those frames must never reach the disk before them (SPEC §4.5 step 2).
            self.file.sync_data().map_err(Error::io("sync"))?;
        }
        self.recovery.scan_end = end;
        Ok(())
    }

    /// A read-write open's scan ended in corruption at `offset` (SPEC §4.4): truncates there if what follows is
    /// zeros and stale frames, or after quarantining it if the policy allows (ADR-0014), else fails.
    fn repair_tail(
        &mut self,
        offset: u64,
        error: &persia_format::Error,
        file_len: u64,
        policy: &TailPolicy<'_, F>,
    ) -> Result<()> {
        let refuse = |acknowledged| Error::CorruptTail {
            offset,
            source: error.clone(),
            acknowledged,
        };
        // `next_frame_seq` is what the scan expected at `offset`.
        let contents = tail::classify(&self.file, offset, file_len, self.next_frame_seq)?;
        match (contents, policy.quarantine, policy.repair) {
            (TailContents::Discardable, ..) => self.recovery.stale_tail = true,
            (TailContents::Garbage, Some((vfs, path)), _)
            | (
                TailContents::MayBeAcknowledged(_) | TailContents::Undecided,
                Some((vfs, path)),
                Repair::Quarantine,
            ) => {
                let copy = tail::quarantine(vfs, path, &self.file, offset, file_len)?;
                // An ordinary crash can end here (a cut commit's frames, ROADMAP 15.2.27), and the file stays until
                // someone removes it, so say so.
                tracing::warn!(
                    container = %path.display(),
                    quarantine = %copy.display(),
                    offset,
                    bytes = file_len.saturating_sub(offset),
                    "opening the container copied a corrupt tail to a quarantine file; truncating the container there"
                );
                self.recovery.quarantined = Some(copy);
            }
            (TailContents::Garbage | TailContents::Undecided, ..) => return Err(refuse(None)),
            (TailContents::MayBeAcknowledged(at), ..) => return Err(refuse(Some(at))),
        }
        // As for a torn tail; the sync that follows recovery makes it durable after the quarantine copy.
        self.file
            .set_len(offset)
            .map_err(Error::io("truncate corrupt tail"))?;
        self.recovery.truncated_from = Some(file_len);
        Ok(())
    }

    /// The container header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// The committed state this handle has ([`Container::superblock`]), as a [`CommittedImage`] to copy (SPEC §4.8,
    /// ROADMAP 10.1.8): the header page as the file holds it, both slots holding that commit, and another handle on
    /// this file ([`ContainerFile::try_clone_handle`], no lock taken) to read `12288..log_end` from. Nothing after
    /// `log_end` is in it: a copy opens at exactly this commit. The writer may go on meanwhile: below a committed
    /// `log_end` it never writes again (SPEC §4.7), and a compaction renames a new file over the path, which the handle
    /// does not follow.
    ///
    /// Where this handle holds the writer lock on the file and locks belong to the process (`!locks_per_handle`), the
    /// second handle is opened once and kept until this container drops, after its lock is released: closing it
    /// earlier would release the lock (ADR-0067).
    ///
    /// # Errors
    /// [`Error::Io`] if the file has no second handle ([`io::ErrorKind::Unsupported`]), or its length or header page
    /// cannot be read; [`Error::Format`] if the file is shorter than `log_end`.
    pub fn committed_image(&self) -> Result<CommittedImage<F>> {
        let mut w = Writer::new();
        let sb = self.active.superblock;
        sb.encode(&mut w)?;
        let clone = || {
            self.file
                .try_clone_handle()
                .map(std::sync::Arc::new)
                .map_err(Error::io("open a second handle"))
        };
        let file = if self.file_locked && !self.file.locks_per_handle() {
            let mut kept = self
                .kept_handle
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(file) = kept.as_ref() {
                std::sync::Arc::clone(file)
            } else {
                let file = clone()?;
                *kept = Some(std::sync::Arc::clone(&file));
                file
            }
        } else {
            clone()?
        };
        CommittedImage::shared(
            file,
            &self.header,
            &persia_format::header::CONTAINER,
            w.as_slice(),
            sb.log_end,
        )
    }

    /// How the container was opened.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The proof that this handle holds the container's writer lock, which opening its blob pack read-write takes
    /// (SPEC §9.3, ROADMAP 9.2.7, ADR-0053): `Some` only for a [`Mode::ReadWrite`] handle, the only kind that took
    /// the lock. It borrows the handle, so it cannot outlive it.
    pub fn writer_proof(&self) -> Option<WriterProof<'_>> {
        (self.mode == Mode::ReadWrite).then_some(WriterProof {
            db_uuid: self.header.db_uuid,
            _container: core::marker::PhantomData,
        })
    }

    /// The committed superblock: the state a crash now would recover.
    pub fn superblock(&self) -> &Superblock {
        &self.active.superblock
    }

    /// Reads the active superblock from the file again (SPEC §4.3).
    ///
    /// [`Container::superblock`] is the slot from when this handle was opened. A read-only open holds no lock, so a
    /// writer may have committed since (SPEC §4.5.1): replay uses a fresh read to tell a Manifest a cut commit left
    /// after `log_end` from one a later commit has published (SPEC §8.6).
    ///
    /// # Errors
    /// [`Error::Format`] if the header or neither slot is valid, or the active slot's offsets do not fit the file;
    /// [`Error::Io`] if the prefix or the length cannot be read.
    pub fn reread_superblock(&self) -> Result<Superblock> {
        let prefix = read_at(&self.file, 0, FIRST_FRAME_OFFSET)?;
        let mut r = Reader::new(&prefix);
        // The same checks as open: a damaged header is not a superblock this build can trust.
        let _header = Header::decode(&mut r)?;
        let active = Superblock::read_active(&mut r)?;
        let file_len = self.file.file_len().map_err(Error::io("stat"))?;
        active.check_bounds(file_len)?;
        Ok(active.superblock)
    }

    /// Which slot holds the committed superblock; the next commit writes the other (SPEC §4.5).
    pub fn active_slot(&self) -> Slot {
        self.active.slot
    }

    /// The end of the valid frames: where the next one goes.
    pub fn end(&self) -> u64 {
        self.end
    }

    /// The `frame_seq` the next appended frame gets.
    pub fn next_frame_seq(&self) -> u64 {
        self.next_frame_seq
    }

    /// Every frame from the committed `wal_start` to [`Container::end`], in order. Those from `log_end` on are
    /// not committed: appended through this handle (durable once synced), or found by recovery (WAL frames synced
    /// after the last commit, SPEC §8.2, or the frames of a commit that did not complete; a read-write open makes
    /// them durable).
    pub fn frames(&self) -> &[FrameRef] {
        &self.frames
    }

    /// The frames after the committed `log_end` (see [`Container::frames`]).
    pub fn uncommitted_frames(&self) -> &[FrameRef] {
        let log_end = self.active.superblock.log_end;
        let first = self.frames.partition_point(|f| f.offset < log_end);
        self.frames.get(first..).unwrap_or_default()
    }

    /// What recovery found when the container was opened.
    pub fn recovery(&self) -> &Recovery {
        &self.recovery
    }

    /// Whether a failed write, truncation or sync stopped this handle from writing (SPEC §4.5): reopen to recover.
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Whether appends since the last [`Container::sync`] are waiting for it.
    pub fn has_unsynced(&self) -> bool {
        self.dirty
    }

    fn writable(&self) -> Result<()> {
        if self.mode == Mode::ReadOnly {
            return Err(Error::ReadOnly {
                reason: ReadOnlyReason::OpenedReadOnly,
            });
        }
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        Ok(())
    }

    /// Runs a write; a failure poisons the handle, since what reached the file is then unknown.
    fn write_op(&mut self, op: &'static str, f: impl FnOnce(&F) -> io::Result<()>) -> Result<()> {
        f(&self.file).map_err(|err| {
            self.poisoned = true;
            Error::io(op)(err)
        })
    }

    /// Appends one frame at [`Container::end`] with the next `frame_seq`. Not durable until [`Container::sync`];
    /// not visible to a reopen until committed or synced.
    ///
    /// # Errors
    /// [`Error::ReadOnly`], [`Error::Poisoned`], [`Error::Encode`] (bad compression level),
    /// [`Error::InvalidInput`] once `frame_seq` or the file offset would be exhausted, or [`Error::Io`] (which
    /// poisons the handle).
    pub fn append(
        &mut self,
        kind: FrameKind,
        payload: &[u8],
        compression: Compression,
    ) -> Result<FrameRef> {
        self.writable()?;
        let frame_seq = self.next_frame_seq;
        // Fails exactly when `frame_seq = u64::MAX`, which is never written (SPEC §4.4).
        let next_frame_seq = frame_seq
            .checked_add(1)
            .ok_or_else(|| Error::InvalidInput("frame_seq exhausted (ADR-0013)".into()))?;
        let mut w = Writer::with_base_offset(self.end);
        encode_frame(&mut w, kind, frame_seq, payload, compression)?;
        let len = u64_from_usize(w.len());
        let end = self
            .end
            .checked_add(len)
            .ok_or_else(|| Error::InvalidInput("container offset exhausted".into()))?;
        let offset = self.end;
        self.write_op("append", |f| f.write_all_at(w.as_slice(), offset))?;
        let frame = FrameRef {
            offset,
            len,
            kind,
            frame_seq,
        };
        self.frames.push(frame);
        self.end = end;
        self.next_frame_seq = next_frame_seq;
        self.dirty = true;
        Ok(frame)
    }

    /// Makes every frame appended so far durable with one `fdatasync` (group commit); nothing to do if none is
    /// waiting (frames found by a read-write open's recovery are already durable). Synced frames survive a crash
    /// even before they are committed: recovery finds them after `log_end`.
    ///
    /// # Errors
    /// [`Error::ReadOnly`], [`Error::Poisoned`], or [`Error::Io`] (which poisons the handle).
    pub fn sync(&mut self) -> Result<()> {
        self.writable()?;
        if self.dirty {
            self.write_op("sync", F::sync_data)?;
            self.dirty = false;
        }
        Ok(())
    }

    /// Publishes every frame appended so far (SPEC §4.5): syncs them, then writes the inactive superblock slot with
    /// `seq + 1`, `log_end` = [`Container::end`] and the next `frame_seq`, and syncs again. Callers append the
    /// Segment and `WalChunk` frames and [`sync`](Container::sync) them before appending the Manifest (step 1), so a
    /// crash can tear at most the Manifest.
    ///
    /// On success the new superblock is committed. On an I/O error the handle is poisoned and the commit may or may
    /// not have happened: a reopen recovers the previous commit or this one, never a mix.
    ///
    /// # Errors
    /// [`Error::InvalidInput`] if `manifest` is not a Manifest frame of this container from the committed
    /// `wal_start` on, if `wal_start` is not a frame start (or the end) at or after the committed `wal_start`, or
    /// once `seq` is exhausted; [`Error::ReadOnly`], [`Error::Poisoned`], or [`Error::Io`].
    pub fn commit(&mut self, commit: Commit) -> Result<()> {
        self.writable()?;
        let old = self.active.superblock;
        let known = self
            .frames
            .binary_search_by_key(&commit.manifest.offset, |f| f.offset)
            .is_ok_and(|i| self.frames.get(i) == Some(&commit.manifest));
        if commit.manifest.kind != FrameKind::Manifest || !known {
            return Err(Error::InvalidInput(format!(
                "{:?} is not a Manifest frame of this container after wal_start",
                commit.manifest
            )));
        }
        let wal_start_ok = commit.wal_start == self.end
            || self
                .frames
                .binary_search_by_key(&commit.wal_start, |f| f.offset)
                .is_ok();
        if !wal_start_ok || commit.wal_start < old.wal_start {
            return Err(Error::InvalidInput(format!(
                "wal_start {} is not a frame start in {}..={}",
                commit.wal_start, old.wal_start, self.end
            )));
        }
        let seq = old
            .seq
            .checked_add(1)
            .ok_or_else(|| Error::InvalidInput("commit seq exhausted".into()))?;
        let superblock = Superblock {
            seq,
            manifest_off: commit.manifest.offset,
            manifest_len: commit.manifest.len,
            log_end: self.end,
            wal_start: commit.wal_start,
            fence_token: commit.fence_token,
            next_frame_seq: self.next_frame_seq,
        };
        // Step 2: the frames, Manifest included, are durable before the slot names them.
        self.sync()?;
        // Step 3.
        let slot = self.active.slot.other();
        let mut w = Writer::new();
        superblock.encode(&mut w)?;
        self.write_op("write superblock", |f| {
            f.write_all_at(w.as_slice(), slot.offset())
        })?;
        self.write_op("sync superblock", F::sync_data)?;
        self.active = ActiveSuperblock { slot, superblock };
        self.frames.retain(|f| f.offset >= commit.wal_start);
        if let Some(mapped) = &mut self.mapped {
            mapped.remap(&self.file, &superblock);
        }
        Ok(())
    }

    /// Reads and validates the frame at `offset`, which must lie below [`Container::end`], and returns its payload,
    /// decompressed under the bomb limit `max_payload` (SPEC §4.4). Works on a poisoned handle too, where it may
    /// return frames that never became durable.
    ///
    /// # Errors
    /// [`Error::InvalidInput`] if `offset` is outside the frames, [`Error::Format`] if the frame there is invalid
    /// or its payload exceeds `max_payload`, or [`Error::Io`].
    pub fn read_frame(&self, offset: u64, max_payload: usize) -> Result<FramePayload> {
        let bytes = self.frame_bytes(offset)?;
        let frame = Frame::decode(&mut bytes.reader())?;
        let payload = frame.payload(max_payload)?.into_owned();
        Ok(FramePayload {
            frame: FrameRef::of(&frame),
            payload,
        })
    }

    /// [`Container::read_frame`] without copying an uncompressed payload: with
    /// [`enable_mapped_reads`](Container::enable_mapped_reads), a committed frame's payload is a slice of the mapping
    /// (SPEC §4.7); otherwise of the buffer it was read into.
    ///
    /// ```
    /// use persia_format::block::Compression;
    /// use persia_format::frame::FrameKind;
    /// use persia_storage::container::{Commit, Container, Mode};
    ///
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// # let mut c = Container::create(&path)?;
    /// # let manifest = c.append(FrameKind::Manifest, b"manifest 1", Compression::None)?;
    /// # c.commit(Commit { manifest, wal_start: c.end(), fence_token: 0 })?;
    /// # drop(c);
    /// let mut c = Container::open(&path, Mode::ReadOnly)?;
    /// // SAFETY: nothing but Persia containers writes this file while it is mapped.
    /// unsafe { c.enable_mapped_reads()? };
    /// let m = c.read_frame_source(c.superblock().manifest_off, 1 << 20)?;
    /// assert_eq!(&*m.payload, b"manifest 1");
    /// assert_eq!(m.payload.base_offset(), m.frame.offset + 24); // just after the frame header
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// As [`Container::read_frame`].
    pub fn read_frame_source(&self, offset: u64, max_payload: usize) -> Result<FrameSource> {
        let bytes = self.frame_bytes(offset)?;
        let frame = Frame::decode(&mut bytes.reader())?;
        let payload = match frame.payload(max_payload)? {
            Cow::Borrowed(stored) => {
                // The stored payload follows the frame header (SPEC §4.4) and lies inside `bytes`, so this slice
                // cannot fail; the assertion catches a layout change that would make it the wrong bytes.
                let start = offset.saturating_add(u64_from_usize(FRAME_HEADER_LEN));
                let payload =
                    bytes.slice(start..start.saturating_add(u64_from_usize(stored.len())))?;
                debug_assert!(stored.is_empty() || payload.as_ptr() == stored.as_ptr());
                payload
            }
            Cow::Owned(decompressed) => ByteSource::new(decompressed.into()),
        };
        Ok(FrameSource {
            frame: FrameRef::of(&frame),
            payload,
        })
    }

    /// The bytes of the frame at `offset`, sized from its header and bounded by [`Container::end`]: a slice of the
    /// mapping if it covers the frame, else read.
    fn frame_bytes(&self, offset: u64) -> Result<ByteSource> {
        let header_len = u64_from_usize(FRAME_HEADER_LEN);
        if offset < FIRST_FRAME_OFFSET
            || offset.checked_add(header_len).is_none_or(|e| e > self.end)
        {
            return Err(Error::InvalidInput(format!(
                "no frame at {offset}: frames are in {FIRST_FRAME_OFFSET}..{}",
                self.end
            )));
        }
        let window = self.mapped.as_ref().and_then(|m| m.window.as_ref());
        // Both ends fit: `offset + header_len` was checked above, and `check_fits` bounds the frame by `end`. The
        // window starts at 12288, so a slice of it within its end cannot fail.
        let head_end = offset.saturating_add(header_len);
        let head = match window {
            Some(w) if head_end <= w.end_offset() => w.slice(offset..head_end)?,
            _ => self.read(offset, header_len)?,
        };
        let header = FrameHeader::decode(&mut head.reader())?;
        header.check_fits(self.end)?;
        let frame_end = offset.saturating_add(header.total_len());
        match window {
            Some(w) if frame_end <= w.end_offset() => Ok(w.slice(offset..frame_end)?),
            _ => self.read(offset, header.total_len()),
        }
    }

    /// Reads bytes of a frame this handle knows. The file ends before them only if it was cut from outside (SPEC §4.7), so
    /// that is corruption; but a read-only handle holds no lock, and past the committed `log_end` a writer's recovery
    /// may truncate under it, which stays the short read it is.
    fn read(&self, offset: u64, len: u64) -> Result<ByteSource> {
        let kept = self.mode == Mode::ReadWrite
            || offset.saturating_add(len) <= self.active.superblock.log_end;
        let bytes = read_at(&self.file, offset, len).map_err(|e| {
            if kept {
                cut_from_outside(e, &self.file, offset, len)
            } else {
                e
            }
        })?;
        Ok(ByteSource::with_base_offset(bytes.into(), offset))
    }

    /// Sorts the live frames below `wal_start` named by the writer and checks that they can be frames there: inside
    /// `12288..wal_start`, not overlapping. Exact duplicates are merged.
    fn live_below_wal(&self, live: &[Range<u64>]) -> Result<Vec<Range<u64>>> {
        let wal_start = self.active.superblock.wal_start;
        let mut sorted = live.to_vec();
        sorted.sort_by_key(|r| (r.start, r.end));
        sorted.dedup();
        let mut prev_end = FIRST_FRAME_OFFSET;
        for r in &sorted {
            if r.start < prev_end || r.end <= r.start || r.end > wal_start {
                return Err(Error::InvalidInput(format!(
                    "live frame {}..{} is not a separate frame in {FIRST_FRAME_OFFSET}..{wal_start}",
                    r.start, r.end
                )));
            }
            prev_end = r.end;
        }
        Ok(sorted)
    }

    /// How much of the container is live, given the live frames below `wal_start` that the writer's manifest
    /// references (SPEC §4.6). Every frame from `wal_start` on counts as live. Ranges are checked for bounds and
    /// overlap only, not read: a wrong range skews the result (compaction does check them).
    ///
    /// # Errors
    /// [`Error::InvalidInput`] if a range is outside `12288..wal_start` or overlaps another.
    pub fn space_usage(&self, live: &[Range<u64>]) -> Result<SpaceUsage> {
        let below: u64 = self
            .live_below_wal(live)?
            .iter()
            .map(|r| r.end.saturating_sub(r.start))
            .fold(0, u64::saturating_add);
        let from_wal = self.end.saturating_sub(self.active.superblock.wal_start);
        Ok(SpaceUsage {
            total: self.end,
            live: FIRST_FRAME_OFFSET
                .saturating_add(below)
                .saturating_add(from_wal),
        })
    }

    /// Writes the compacted container into `target`, an empty file, and returns it open read-write together with
    /// where every frame moved (SPEC §4.6). `live` names the live frames below `wal_start` (byte ranges, as the
    /// manifest records them); every frame from `wal_start` on is copied too. `manifest` builds the new Manifest
    /// payload from the [`Relocation`]; it is stored with `compression`. An error it returns fails the compaction
    /// before anything is committed in `target` (the writer may find, only then, that it cannot build its manifest).
    ///
    /// Unsynced appends are synced first; a failure there poisons this handle like any failed sync. Otherwise this
    /// container's file is only read, so on error it is unchanged and still writable, and `target` is garbage.
    /// [`Container::compact`] wraps this with the temporary file and the rename.
    ///
    /// `live` must come from the writer's own manifest: a range is accepted if the bytes there decode as one valid
    /// frame of exactly that length. The [`Relocation`] passed to `manifest` covers the frames below `log_end` (a
    /// manifest never references uncommitted frames); the returned one also covers the tail.
    ///
    /// # Errors
    /// [`Error::ReadOnly`], [`Error::Poisoned`], [`Error::Locked`] (on `target`), [`Error::InvalidInput`] for bad
    /// `live` ranges (also a range that is not exactly one frame) or a non-empty `target`, [`Error::Format`] if a
    /// frame to copy is corrupt, [`Error::Encode`], or [`Error::Io`].
    pub fn compact_into<G: ContainerFile>(
        &mut self,
        target: G,
        live: &[Range<u64>],
        manifest: impl FnOnce(&Relocation) -> Result<Vec<u8>>,
        compression: Compression,
    ) -> Result<(Container<G>, Relocation)> {
        self.compact_locked_by(target, live, manifest, compression, LockedBy::File)
    }

    /// [`Container::compact_into`], taking the lock on `target` unless the caller holds one beside the container.
    fn compact_locked_by<G: ContainerFile>(
        &mut self,
        target: G,
        live: &[Range<u64>],
        manifest: impl FnOnce(&Relocation) -> Result<Vec<u8>>,
        compression: Compression,
        lock: LockedBy,
    ) -> Result<(Container<G>, Relocation)> {
        self.writable()?;
        self.sync()?;
        let file_locked = lock == LockedBy::File;
        if file_locked {
            take_lock(&target)?;
        }
        // Armed until the new container owns the lock, including every `?` below.
        let mut guard = UnlockGuard {
            file: &target,
            armed: file_locked,
        };
        let target_len = target.file_len().map_err(Error::io("stat"))?;
        if target_len != 0 {
            return Err(Error::InvalidInput(format!(
                "compaction writes into an empty file, not one of {target_len} bytes"
            )));
        }
        let old = self.active.superblock;
        let live = self.live_below_wal(live)?;
        let mut out = Rewriter {
            target: &target,
            end: FIRST_FRAME_OFFSET,
            next_frame_seq: self.next_frame_seq,
            moved: Vec::new(),
        };
        for r in &live {
            out.copy(self, r.start, r.end.saturating_sub(r.start))?;
        }
        let (committed, tail): (Vec<FrameRef>, Vec<FrameRef>) =
            self.frames.iter().partition(|f| f.offset < old.log_end);
        let wal_first = out.moved.len();
        for f in &committed {
            out.copy(self, f.offset, f.len)?;
        }
        // Decided before the Manifest is built, which must hold it: where the old `wal_start` frame moved, or, with
        // an empty WAL range, the new Manifest frame itself, as after any commit (SPEC §4.6 step 3).
        let wal_start = out
            .moved
            .get(wal_first)
            .filter(|_| !committed.is_empty())
            .map_or(out.end, |(_, new)| new.offset);
        let relocation = Relocation {
            moved: out.moved.clone(),
            wal_start,
        };
        let manifest = out.append(FrameKind::Manifest, &manifest(&relocation)?, compression)?;
        let superblock = Superblock {
            seq: old
                .seq
                .checked_add(1)
                .ok_or_else(|| Error::InvalidInput("commit seq exhausted".into()))?,
            manifest_off: manifest.offset,
            manifest_len: manifest.len,
            log_end: manifest.end(),
            wal_start,
            fence_token: old.fence_token,
            next_frame_seq: out.next_frame_seq,
        };
        for f in &tail {
            out.copy(self, f.offset, f.len)?;
        }
        let header = self.header.for_write();
        let mut w = Writer::new();
        header.encode(&mut w)?;
        superblock.encode(&mut w)?;
        superblock.encode(&mut w)?;
        target
            .write_all_at(w.as_slice(), 0)
            .map_err(Error::io("write header"))?;
        target.sync_data().map_err(Error::io("sync"))?;

        let parts = CompactedParts {
            end: out.end,
            next_frame_seq: out.next_frame_seq,
            moved: std::mem::take(&mut out.moved),
            wal_first,
            wal_start,
            manifest,
            header,
            superblock,
        };
        // End `out`'s borrow of `target` before the container takes the file.
        drop(out);
        guard.armed = false;
        drop(guard);
        Ok(assemble_compacted(target, file_locked, parts))
    }
}

/// What [`assemble_compacted`] needs besides the file it opens.
struct CompactedParts {
    end: u64,
    next_frame_seq: u64,
    moved: Vec<(FrameRef, FrameRef)>,
    wal_first: usize,
    wal_start: u64,
    manifest: FrameRef,
    header: Header,
    superblock: Superblock,
}

/// The container a compaction just wrote into `target`, and where each frame moved.
fn assemble_compacted<G: ContainerFile>(
    target: G,
    file_locked: bool,
    parts: CompactedParts,
) -> (Container<G>, Relocation) {
    let CompactedParts {
        end,
        next_frame_seq,
        moved,
        wal_first,
        wal_start,
        manifest,
        header,
        superblock,
    } = parts;
    let mut frames: Vec<FrameRef> = moved
        .get(wal_first..)
        .unwrap_or_default()
        .iter()
        .map(|(_, new)| *new)
        .filter(|frame| frame.offset >= wal_start)
        .collect();
    if manifest.offset >= wal_start {
        frames.push(manifest);
    }
    frames.sort_by_key(|frame| frame.offset);
    let container = Container {
        file: target,
        header,
        mode: Mode::ReadWrite,
        active: ActiveSuperblock {
            slot: Slot::A,
            superblock,
        },
        end,
        next_frame_seq,
        frames,
        dirty: false,
        poisoned: false,
        recovery: Recovery {
            scan_end: ScanEnd::Clean { offset: end },
            truncated_from: None,
            quarantined: None,
            stale_tail: false,
        },
        location: None,
        mapped: None,
        file_locked,
        unlock_file: release_writer_lock,
        kept_handle: std::sync::Mutex::new(None),
        ranges_handle: std::sync::Mutex::new(None),
    };
    (container, Relocation { moved, wal_start })
}

/// Reads `len` bytes at `offset`, which the caller has bounded by the file length. The buffer is reserved fallibly, so
/// a frame too large to hold is [`Error::OutOfMemory`], then filled by [`ContainerFile::append_exact_at`], which
/// need not zero it first (ROADMAP 15.2.45).
fn read_at<F: ContainerFile>(file: &F, offset: u64, len: u64) -> Result<Vec<u8>> {
    let oom = || Error::OutOfMemory { bytes: len };
    let len = usize::try_from(len).map_err(|_| oom())?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|_| oom())?;
    file.append_exact_at(&mut buf, len, offset)
        .map_err(Error::io("read"))?;
    Ok(buf)
}

/// `error`, of a read of `len` bytes at `offset` that the file must hold: a file that ends before them was cut from
/// outside, which no Persia writer does (SPEC §4.7), so a short read is corruption and not a failure of the device.
fn cut_from_outside<F: ContainerFile>(error: Error, file: &F, offset: u64, len: u64) -> Error {
    match error {
        Error::Io { source, .. } if source.kind() == io::ErrorKind::UnexpectedEof => {
            // What the file still holds of them (best effort: its length now, which may have moved again).
            let available = file
                .file_len()
                .map_or(0, |now| now.saturating_sub(offset).min(len));
            Error::Format(persia_format::Error::Corrupt {
                offset,
                reason: Corruption::UnexpectedEof {
                    needed: len,
                    available,
                },
            })
        }
        e => e,
    }
}

/// Scans the range of `scanner` in `file` with bounded memory (ROADMAP 2.4.12), appending the valid frames to
/// `frames`; returns the stopped scanner and why it stopped.
fn scan<F: ContainerFile>(
    file: &F,
    mut scanner: StreamScanner,
    frames: &mut Vec<FrameRef>,
) -> Result<(StreamScanner, ScanEnd)> {
    let mut read = |offset, buf: &mut [u8]| file.read_exact_at(buf, offset);
    while let Some(h) = scanner.next_frame(&mut read).map_err(Error::io("read"))? {
        frames.push(FrameRef::of_header(&h));
    }
    let end = scanner.end().cloned().unwrap_or(ScanEnd::Clean {
        offset: scanner.offset(),
    });
    Ok((scanner, end))
}

/// Checks that the superblock's manifest is one valid Manifest frame of exactly `manifest_len` bytes (SPEC §4.3).
fn check_manifest<F: ContainerFile>(file: &F, sb: &Superblock) -> Result<()> {
    // `check_bounds` put the frame inside the file, so its end fits.
    let range_end = sb.manifest_off.saturating_add(sb.manifest_len);
    let mut scanner = StreamScanner::new(sb.manifest_off, range_end);
    let mut read = |offset, buf: &mut [u8]| file.read_exact_at(buf, offset);
    let Some(frame) = scanner.next_frame(&mut read).map_err(Error::io("read"))? else {
        let error = scanner.end().and_then(ScanEnd::error).cloned();
        return Err(Error::Format(error.unwrap_or(
            persia_format::Error::Corrupt {
                offset: sb.manifest_off,
                reason: Corruption::NotAManifest { kind: 0, len: 0 },
            },
        )));
    };
    if frame.kind() != FrameKind::Manifest || frame.total_len() != sb.manifest_len {
        return Err(Error::Format(persia_format::Error::Corrupt {
            offset: sb.manifest_off,
            reason: Corruption::NotAManifest {
                kind: frame.kind().to_u8(),
                len: frame.total_len(),
            },
        }));
    }
    Ok(())
}

/// The committed frames of `wal_start..log_end`, validated (SPEC §8.6; ADR-0013): every one valid, ending exactly
/// at `log_end`, one `frame_seq` run whose last value is `next_frame_seq - 1`. None is ever truncated.
fn committed_frames<F: ContainerFile>(file: &F, sb: &Superblock) -> Result<Vec<FrameRef>> {
    let mut frames = Vec::new();
    let scanner = StreamScanner::new(sb.wal_start, sb.log_end).contiguous();
    match scan(file, scanner, &mut frames)?.1 {
        ScanEnd::Clean { .. } => {}
        // A torn tail below `log_end` is still corruption: these frames were committed.
        ScanEnd::TornTail { error, .. }
        | ScanEnd::Corrupt { error, .. }
        | ScanEnd::Unsupported { error, .. } => return Err(Error::Format(error)),
    }
    if let Some(last) = frames.last() {
        let expected = sb.next_frame_seq.saturating_sub(1);
        if last.frame_seq != expected {
            return Err(Error::Format(persia_format::Error::Corrupt {
                offset: last.offset.saturating_add(16),
                reason: Corruption::FrameSeqMismatch {
                    expected,
                    found: last.frame_seq,
                },
            }));
        }
    }
    Ok(frames)
}

/// Takes the exclusive writer lock on `file` without waiting (SPEC §8.4).
fn take_lock<F: ContainerFile>(file: &F) -> Result<()> {
    match file.try_lock() {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::Locked),
        Err(err) => Err(Error::io("lock")(err)),
    }
}

impl Container<sim::SimFile> {
    /// The simulated file, for tests to inspect, fault or crash it. A real [`File`] is not exposed: writing it
    /// directly would bypass poisoning and the `frame_seq` run.
    pub fn file(&self) -> &sim::SimFile {
        &self.file
    }
}

/// How much of a container is live (SPEC §4.6), from [`Container::space_usage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceUsage {
    /// The end of the valid frames.
    pub total: u64,
    /// The prefix, the live frames below `wal_start`, and everything from `wal_start` on.
    pub live: u64,
}

/// The dead-space ratio at which compaction is due by default (SPEC §4.6).
pub const DEFAULT_DEAD_SPACE_PERCENT: u8 = 40;

/// Most times a read-only open rescans a tail that a writer truncated under it (SPEC §4.5.1).
const MAX_READ_ONLY_RESCANS: u32 = 8;

impl SpaceUsage {
    /// Bytes compaction would reclaim.
    pub fn dead(&self) -> u64 {
        self.total.saturating_sub(self.live)
    }

    /// Whether dead bytes reach `percent` of the total; never when nothing is dead.
    ///
    /// ```
    /// use persia_storage::container::SpaceUsage;
    ///
    /// let usage = SpaceUsage { total: 1000, live: 600 };
    /// assert!(usage.is_due(40));
    /// assert!(!usage.is_due(41));
    /// ```
    pub fn is_due(&self, percent: u8) -> bool {
        self.dead() > 0
            && u128::from(self.dead()).saturating_mul(100)
                >= u128::from(self.total).saturating_mul(u128::from(percent))
    }
}

/// Where compaction moved each frame: old frame to new frame, in old-offset order (SPEC §4.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relocation {
    moved: Vec<(FrameRef, FrameRef)>,
    wal_start: u64,
}

impl Relocation {
    /// The `wal_start` of the compacted container (SPEC §4.6 step 3), which the new Manifest must hold.
    pub fn wal_start(&self) -> u64 {
        self.wal_start
    }

    /// The new frame of the old frame at `old_offset`, if it was copied.
    pub fn get(&self, old_offset: u64) -> Option<FrameRef> {
        let i = self
            .moved
            .binary_search_by_key(&old_offset, |(old, _)| old.offset)
            .ok()?;
        self.moved.get(i).map(|(_, new)| *new)
    }

    /// Every `(old, new)` pair, in old-offset order.
    pub fn iter(&self) -> impl Iterator<Item = (FrameRef, FrameRef)> + '_ {
        self.moved.iter().copied()
    }

    /// How many frames were copied.
    pub fn len(&self) -> usize {
        self.moved.len()
    }

    /// Whether no frame was copied.
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty()
    }
}

/// Appends renumbered copies of frames to a compaction target.
struct Rewriter<'a, G> {
    target: &'a G,
    end: u64,
    next_frame_seq: u64,
    moved: Vec<(FrameRef, FrameRef)>,
}

impl<G: ContainerFile> Rewriter<'_, G> {
    fn take_seq(&mut self) -> Result<u64> {
        let seq = self.next_frame_seq;
        self.next_frame_seq = seq
            .checked_add(1)
            .ok_or_else(|| Error::InvalidInput("frame_seq exhausted (ADR-0013)".into()))?;
        Ok(seq)
    }

    fn write(&mut self, w: &Writer, kind: FrameKind, frame_seq: u64) -> Result<FrameRef> {
        let len = u64_from_usize(w.len());
        let offset = self.end;
        self.end = offset
            .checked_add(len)
            .ok_or_else(|| Error::InvalidInput("container offset exhausted".into()))?;
        self.target
            .write_all_at(w.as_slice(), offset)
            .map_err(Error::io("write compacted frame"))?;
        Ok(FrameRef {
            offset,
            len,
            kind,
            frame_seq,
        })
    }

    /// Copies the frame at `offset` of `from`, checking it is `len` bytes long. Streams it, validating it on the way,
    /// so memory stays bounded whatever its size (ROADMAP 2.4.17): a corrupt frame is only detected at its end, by
    /// which time most of its copy is in the target, which an error leaves as garbage anyway.
    fn copy<F: ContainerFile>(&mut self, from: &Container<F>, offset: u64, len: u64) -> Result<()> {
        let seq = self.take_seq()?;
        let start = self.end;
        let mut at = start;
        let target = self.target;
        // Through `pread`, not the mapped window: compaction reads each byte once, so a mapping would only add page
        // faults, and frames past `log_end` are not mapped anyway.
        let mut read = |o, buf: &mut [u8]| {
            from.file
                .read_exact_at(buf, o)
                .map_err(Error::io("read"))
                .map_err(|e| cut_from_outside(e, &from.file, o, u64_from_usize(buf.len())))
        };
        let mut write = |bytes: &[u8]| {
            target
                .write_all_at(bytes, at)
                .map_err(Error::io("write compacted frame"))?;
            // Bounded by the frame's total length, checked below to fit after `start`.
            at = at.saturating_add(u64_from_usize(bytes.len()));
            Ok(())
        };
        // Frames are read up to `end`, so a range running past a frame is caught by the length check below.
        let header = StreamScanner::new(offset, from.end).reframe(seq, &mut read, &mut write)??;
        let total = header.total_len();
        if total != len {
            return Err(Error::InvalidInput(format!(
                "live range at {offset} is not one frame: the frame there is {total} bytes"
            )));
        }
        self.end = start
            .checked_add(total)
            .ok_or_else(|| Error::InvalidInput("container offset exhausted".into()))?;
        if at != self.end {
            return Err(Error::InvalidInput(format!(
                "compaction wrote {} bytes of the {total}-byte copy of the frame at {offset}",
                at.saturating_sub(start)
            )));
        }
        let new = FrameRef {
            offset: start,
            len: total,
            kind: header.kind(),
            frame_seq: seq,
        };
        self.moved.push((FrameRef::of_header(&header), new));
        Ok(())
    }

    fn append(
        &mut self,
        kind: FrameKind,
        payload: &[u8],
        compression: Compression,
    ) -> Result<FrameRef> {
        let seq = self.take_seq()?;
        let mut w = Writer::with_base_offset(self.end);
        encode_frame(&mut w, kind, seq, payload, compression)?;
        self.write(&w, kind, seq)
    }
}

/// What recovery may do with a corrupt tail (ADR-0014): quarantine needs the container's path.
#[derive(Debug)]
struct TailPolicy<'a, F> {
    quarantine: Option<(&'a dyn Vfs<File = F>, &'a Path)>,
    repair: Repair,
}

impl<F> Clone for TailPolicy<'_, F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F> Copy for TailPolicy<'_, F> {}

impl<F> Default for TailPolicy<'_, F> {
    fn default() -> Self {
        Self {
            quarantine: None,
            repair: Repair::Safe,
        }
    }
}

/// Where a writer's lock is: on the container file itself ([`ContainerFile::try_lock`]), or beside it
/// ([`Vfs::lock_beside`], Windows), held by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LockedBy {
    File,
    Beside,
}

#[cfg(all(test, unix))]
mod lock_release {
    use super::*;

    /// `flock` belongs to the open file description. A duplicate (`dup`, or a child between `fork` and `exec`)
    /// keeps the lock after `close`. Drop must unlock explicitly, or the next writer waits on a handle that is
    /// already gone (nightly `kill_9_loop_keeps_every_acknowledged_write`).
    #[test]
    fn dropping_the_writer_unlocks_while_a_duplicate_descriptor_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let writer = Container::create(&path).unwrap();
        let dup = writer.file.try_clone().unwrap();
        let blocked = Container::open(&path, Mode::ReadWrite);
        assert!(
            matches!(blocked, Err(Error::Locked)),
            "the duplicate must share the writer lock, or this test proves nothing: {blocked:?}"
        );
        drop(writer);
        let again = Container::open(&path, Mode::ReadWrite).unwrap_or_else(|err| {
            panic!(
                "drop must release the lock while the duplicate is still open: {}",
                crate::causes::Causes(&err)
            )
        });
        drop(again);
        // The duplicate is still open here: the assertion above already required the reopen to succeed first.
        drop(dup);
    }

    /// A read-only open takes no lock, so it does not keep a writer out after the writer is dropped, and dropping
    /// the reader does not unlock a lock it never held.
    #[test]
    fn a_read_only_handle_does_not_hold_the_writer_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let writer = Container::create(&path).unwrap();
        drop(writer);
        let reader = Container::open(&path, Mode::ReadOnly).unwrap();
        let writer = Container::open(&path, Mode::ReadWrite).unwrap();
        drop(reader);
        drop(writer);
        Container::open(&path, Mode::ReadWrite).unwrap();
    }
}
