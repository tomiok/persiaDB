//! What a read-write open does with the bytes after a scan that ends in corruption (SPEC §4.4, §4.5.1; ADR-0014;
//! ROADMAP 2.4.10).
//!
//! The bytes after the stop are searched for valid frames. One whose `frame_seq` is at least the one expected at
//! the stop may be an acknowledged write (a synced WAL frame behind a damaged one): it is never discarded unless the
//! caller asks for [`Repair::Quarantine`]. One with a lower `frame_seq` can never be acknowledged data (ADR-0013): a
//! leftover, e.g. a stale block exposed by a crash during a file extension. A `Segment`, `TombstoneSidecar` or `Manifest`
//! frame cannot be either, whatever its `frame_seq` (ROADMAP 15.2.27): after `log_end` it belongs to a commit cut
//! before its superblock slot (SPEC §4.5), so it does not refuse the open and the search goes on behind it, but its
//! payload may hold the only copy of acknowledged records, so it is quarantined with the rest. Zeros and stale
//! frames are truncated like a torn tail. Anything else (the remains of an append whose pages reached the disk out
//! of order, a cut commit's frames) is first copied to a quarantine file next to the container, then truncated.

use std::io;
use std::path::{Path, PathBuf};

use persia_format::frame::{FRAME_MAGIC, FrameKind, StreamScanner};
use persia_format::widen::u64_from_usize;

use super::path::temp_path;
use super::{ContainerFile, Error, Result};
use crate::local::fs::parent_or_cwd;
use crate::vfs::Vfs;

/// How much a corruption search or quarantine copy reads at once.
const CHUNK: u64 = 64 * 1024;

/// What a read-write open may do with the bytes after a scan that ends in corruption (SPEC §4.5.1, ADR-0014).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repair {
    /// Truncate zeros and stale frames; quarantine other bytes first; refuse ([`Error::CorruptTail`]) if a frame
    /// there may hold an acknowledged write.
    ///
    /// A cut commit's `Segment`, `TombstoneSidecar` or `Manifest` frames never refuse (ROADMAP 15.2.27). One loss
    /// is accepted for that: a synced WAL frame at the stop damaged after its sync (media corruption, not a crash)
    /// with only such frames behind it opens, and its acknowledged records are then only in the quarantine file
    /// ([`Recovery::quarantined`](super::Recovery::quarantined)). Nothing here can tell it from a stop at the cut
    /// commit's own torn frame: a damaged header is covered only by the CRC in its trailer, and which records a
    /// segment covers is the engine's to read (SPEC §4.4, ADR-0014).
    #[default]
    Safe,
    /// Like [`Repair::Safe`], but frames that may hold acknowledged writes are quarantined and truncated too, so
    /// the container opens with what precedes the corruption. Their bytes stay in the quarantine file.
    Quarantine,
}

/// What follows the stop of a corrupt scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TailContents {
    /// Only zeros and frames whose `frame_seq` is below the expected one.
    Discardable,
    /// Other non-zero bytes (a cut commit's `Segment`, `TombstoneSidecar` or `Manifest` frame included), but no valid
    /// frame that could continue the run.
    Garbage,
    /// A valid frame at this offset whose `frame_seq` is at least the expected one and whose kind a sync alone
    /// acknowledges (not a `Segment`, `TombstoneSidecar` or `Manifest` frame, which only a completed commit does), or
    /// whose flags this build does not know (a newer writer's frame, which nothing may truncate, SPEC §4.4).
    MayBeAcknowledged(u64),
    /// The search gave up: candidate frames claimed so many bytes that checking them would cost more than
    /// [`READ_BUDGET_FACTOR`] times the tail. Nothing is known, so nothing may be discarded.
    Undecided,
}

/// A search may read at most this many times the tail's length (plus one chunk): every 8-aligned word holding the
/// frame magic is checked as a frame, and a hostile tail could otherwise make each check read to the end.
const READ_BUDGET_FACTOR: u64 = 4;

/// Classifies `from..len` of `file`, where `from` is 8-aligned and a scan expected `expected` as the next
/// `frame_seq`. Frames start 8-aligned, so only aligned words are tried as frame starts. Reads are bounded by
/// [`READ_BUDGET_FACTOR`].
pub(super) fn classify<F: ContainerFile>(
    file: &F,
    from: u64,
    len: u64,
    expected: u64,
) -> Result<TailContents> {
    let tail = len.saturating_sub(from);
    let mut budget = tail
        .saturating_mul(READ_BUDGET_FACTOR)
        .saturating_add(CHUNK);
    let mut read = |offset, buf: &mut [u8]| -> core::result::Result<(), Stop> {
        budget = budget
            .checked_sub(u64_from_usize(buf.len()))
            .ok_or(Stop::OverBudget)?;
        file.read_exact_at(buf, offset).map_err(Stop::Io)
    };
    match search(&mut read, from, len, expected) {
        Ok(contents) => Ok(contents),
        Err(Stop::OverBudget) => Ok(TailContents::Undecided),
        Err(Stop::Io(err)) => Err(Error::io("read")(err)),
    }
}

/// Whether a frame of `kind` is acknowledged only by the commit it belongs to (SPEC §4.5: a `Segment` or
/// `TombstoneSidecar` frame by step 3's superblock slot, a `Manifest` frame likewise), so that after `log_end` it
/// belongs to a commit that did not complete and holds no acknowledged write, whatever its `frame_seq` (ROADMAP
/// 15.2.27). A `WalChunk` frame is acknowledged by its sync alone (SPEC §8.2) and is the frame ADR-0014's rule is
/// for; a `Padding`, blob or unknown kind no writer of a container appends today stays under that rule, since
/// nothing here vouches for it. "Cut" holds under the writer lock: a read-only open beside a live writer may read a
/// stale `log_end`, behind which such a frame may since have been committed; it only reads, and a garbage tail and one that
/// may hold acknowledged writes both leave its `stale_tail` clear, so nothing it reports changes (SPEC §4.5.1).
const fn only_a_commit_acknowledges(kind: FrameKind) -> bool {
    matches!(
        kind,
        FrameKind::Segment | FrameKind::TombstoneSidecar | FrameKind::Manifest
    )
}

/// Why a search stopped early.
enum Stop {
    Io(io::Error),
    OverBudget,
}

fn search(
    read: &mut impl FnMut(u64, &mut [u8]) -> core::result::Result<(), Stop>,
    from: u64,
    len: u64,
    expected: u64,
) -> core::result::Result<TailContents, Stop> {
    let mut garbage = false;
    // A window of the file at `buf_at`, refilled only when `at` leaves it: skipping a stale frame inside the window
    // reads nothing again, so a tail of many small frames costs one pass plus each frame's own check.
    let mut buf = Vec::new();
    let mut buf_at = from;
    let mut at = from;
    while at < len {
        let window_end = buf_at.saturating_add(u64_from_usize(buf.len()));
        if at < buf_at || at >= window_end {
            let n = usize::try_from(CHUNK.min(len.saturating_sub(at))).unwrap_or(0);
            buf.resize(n, 0);
            read(at, &mut buf)?;
            buf_at = at;
        }
        let i = usize::try_from(at.saturating_sub(buf_at)).unwrap_or(usize::MAX);
        let word = buf
            .get(i..buf.len().min(i.saturating_add(8)))
            .unwrap_or_default();
        if word.starts_with(&FRAME_MAGIC) {
            match StreamScanner::new(at, len).check_frame(&mut *read)? {
                Ok(frame) if frame.frame_seq() < expected => {
                    // A stale frame: skip it whole, so bytes inside it are never taken for frames.
                    at = at.saturating_add(frame.total_len());
                    continue;
                }
                Ok(frame) if only_a_commit_acknowledges(frame.kind()) => {
                    // A frame of a commit that was cut before its slot (SPEC §4.5): whatever its `frame_seq`, it
                    // is not itself an acknowledged write, so it does not refuse the open, and it is skipped whole
                    // so that a WAL frame synced behind it is still found. Its payload may hold the only copy of
                    // acknowledged records (a synced WAL frame at the stop, damaged, that a later flush covered),
                    // so it is garbage: copied aside before the truncation, never discarded (ADR-0014).
                    garbage = true;
                    at = at.saturating_add(frame.total_len());
                    continue;
                }
                Ok(_) | Err(persia_format::Error::Unsupported { .. }) => {
                    return Ok(TailContents::MayBeAcknowledged(at));
                }
                Err(_) => {}
            }
        }
        garbage |= word.iter().any(|&b| b != 0);
        at = at.saturating_add(8);
    }
    Ok(if garbage {
        TailContents::Garbage
    } else {
        TailContents::Discardable
    })
}

/// Copies `from..len` of `file` to a new file `<name>.quarantine.<from>.<nonce>.<n>` next to `path`, durably
/// (file and directory synced), and returns its path. The container is not touched.
pub(super) fn quarantine<F: ContainerFile>(
    vfs: &dyn Vfs<File = F>,
    path: &Path,
    file: &F,
    from: u64,
    len: u64,
) -> Result<PathBuf> {
    let target = temp_path(path, &format!(".quarantine.{from:016x}"))?;
    let copy = vfs
        .create_new(&target)
        .map_err(Error::io("create quarantine file"))?;
    copy_tail(vfs, &copy, &target, file, from, len).map_err(|err| {
        // A partial copy is useless; remove it, so failed attempts (e.g. a full disk) do not pile up.
        drop(copy);
        match vfs.remove_file(&target) {
            Ok(()) => err,
            Err(cleanup) => Error::Io {
                op: "quarantine",
                source: io::Error::other(format!(
                    "{err}; removing {} also failed: {cleanup}",
                    target.display()
                )),
            },
        }
    })?;
    Ok(target)
}

/// Copies `from..len` of `file` into `copy` at `target`, durably.
fn copy_tail<F: ContainerFile>(
    vfs: &dyn Vfs<File = F>,
    copy: &F,
    target: &Path,
    file: &F,
    from: u64,
    len: u64,
) -> Result<()> {
    let mut buf = Vec::new();
    let mut at = from;
    while at < len {
        let n = usize::try_from(CHUNK.min(len.saturating_sub(at))).unwrap_or(0);
        buf.resize(n, 0);
        file.read_exact_at(&mut buf, at)
            .map_err(Error::io("read"))?;
        copy.write_all_at(&buf, at.saturating_sub(from))
            .map_err(Error::io("write quarantine file"))?;
        at = at.saturating_add(u64_from_usize(n));
    }
    copy.sync_data()
        .map_err(Error::io("sync quarantine file"))?;
    vfs.sync_dir(parent_or_cwd(target))
        .map_err(Error::io("sync directory"))
}
