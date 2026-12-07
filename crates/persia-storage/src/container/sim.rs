//! An in-memory [`ContainerFile`] that models what survives a crash, for crash-safety tests of the container
//! (ROADMAP 2.4.3.1).
//!
//! The file keeps two images: what readers see now, and what is durable (as of the last successful
//! [`sync_data`](ContainerFile::sync_data)). A fault fails one mutating call and, like a process death, every later
//! one ([`SimFault`]). [`SimFile::crash`] then produces the file a restart would find: the durable image plus
//! some, all or none of the unsynced writes, at sector granularity ([`CrashLoss`]).

use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use persia_format::widen::u64_from_usize;

use super::file::ContainerFile;
use crate::retry::Jitter;

/// The unit in which a [`CrashLoss::Seeded`] crash keeps or loses unsynced writes: a disk writes a sector whole or
/// not at all.
pub const SECTOR: u64 = 512;

/// Which mutating call (`write_all_at`, `set_len`, `sync_data`, counted from 0) fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimFault {
    /// Call `n` fails without effect.
    FailAt(u64),
    /// Call `n` takes effect, then reports an error (a write or sync whose outcome the caller cannot know).
    ApplyThenFail(u64),
}

/// What a [`SimFile::crash`] keeps of the writes since the last successful sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashLoss {
    /// Everything unsynced is lost.
    All,
    /// Everything unsynced survives, as if the OS flushed it before the crash.
    Nothing,
    /// A seeded subset survives: each sector of each unsynced write, and each length change, independently; the
    /// file may keep its grown length with zeros where data was lost (SPEC §4.4's torn-tail model) or go back to its
    /// synced length. Deterministic for a seed.
    Seeded(u64),
}

/// An unsynced change, in call order.
#[derive(Debug, Clone)]
enum Pending {
    Write { offset: u64, data: Vec<u8> },
    SetLen(u64),
}

#[derive(Debug, Default)]
struct Inner {
    current: Vec<u8>,
    durable: Vec<u8>,
    pending: Vec<Pending>,
}

/// A fault schedule: shared by the clones of a file, and by every file of a [`SimFs`](crate::vfs::sim::SimFs).
#[derive(Debug, Default)]
pub(crate) struct Faults {
    mutations: u64,
    fault: Option<SimFault>,
    crashed: bool,
}

impl Faults {
    /// Counts a mutating call and applies the armed fault: `Ok(true)` to run it and succeed, `Ok(false)` to run it
    /// and then fail, `Err` to fail without running it.
    pub(crate) fn begin(&mut self) -> io::Result<bool> {
        let n = self.mutations;
        self.mutations = n.saturating_add(1);
        if self.crashed {
            return Err(io::Error::other("simulated crash: the process is gone"));
        }
        match self.fault {
            Some(SimFault::FailAt(k)) if k == n => {
                self.crashed = true;
                Err(io::Error::other(format!("simulated failure of call {n}")))
            }
            Some(SimFault::ApplyThenFail(k)) if k == n => {
                self.crashed = true;
                Ok(false)
            }
            _ => Ok(true),
        }
    }

    /// The result of a call that [`Faults::begin`] let run.
    pub(crate) fn finish(ok: bool) -> io::Result<()> {
        if ok {
            Ok(())
        } else {
            Err(io::Error::other(
                "simulated failure after the call took effect",
            ))
        }
    }

    pub(crate) fn set(&mut self, fault: Option<SimFault>) {
        self.fault = fault;
    }

    pub(crate) fn mutations(&self) -> u64 {
        self.mutations
    }

    pub(crate) fn crashed(&self) -> bool {
        self.crashed
    }
}

/// Locks a mutex whose data stays consistent across a panic (every update is a single assignment or push).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The `(offset, len)` ranges a file was asked to read ahead, in call order.
type Advised = Vec<(u64, u64)>;

/// An in-memory file with crash semantics. Clones share the file.
///
/// ```
/// use persia_storage::container::sim::{CrashLoss, SimFault, SimFile};
/// use persia_storage::container::ContainerFile;
///
/// let file = SimFile::new();
/// file.write_all_at(b"synced", 0)?;
/// file.sync_data()?;
/// file.write_all_at(b"!", 6)?;
/// file.set_fault(Some(SimFault::FailAt(file.mutations())));
/// assert!(file.sync_data().is_err()); // the process dies here
/// assert!(file.write_all_at(b"?", 7).is_err());
/// assert_eq!(file.crash(CrashLoss::All).bytes(), b"synced");
/// assert_eq!(file.crash(CrashLoss::Nothing).bytes(), b"synced!");
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Clone, Default)]
pub struct SimFile {
    inner: Arc<Mutex<Inner>>,
    faults: Arc<Mutex<Faults>>,
    /// The ranges [`ContainerFile::advise_willneed`] was asked for, in call order, once [`Self::record_advice`]
    /// turned the recording on; `None` (the default) keeps nothing.
    advised: Arc<Mutex<Option<Advised>>>,
}

impl std::fmt::Debug for SimFile {
    // Sizes, not contents: a container is at least 12 KiB.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.lock();
        let faults = lock(&self.faults);
        f.debug_struct("SimFile")
            .field("len", &inner.current.len())
            .field("durable_len", &inner.durable.len())
            .field("unsynced", &inner.pending.len())
            .field("faults", &*faults)
            .finish_non_exhaustive()
    }
}

impl SimFile {
    /// An empty file.
    pub fn new() -> Self {
        Self::default()
    }

    /// A file holding `bytes`, all durable.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self::with_faults(bytes, Arc::default())
    }

    /// A durable file holding `bytes` whose mutating calls count against `faults`.
    pub(crate) fn with_faults(bytes: Vec<u8>, faults: Arc<Mutex<Faults>>) -> Self {
        let inner = Inner {
            durable: bytes.clone(),
            current: bytes,
            pending: Vec::new(),
        };
        Self {
            inner: Arc::new(Mutex::new(inner)),
            faults,
            advised: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    /// Arms (or with `None` disarms) a fault. Mutating calls are counted from the file's creation (for a file of a
    /// [`SimFs`](crate::vfs::sim::SimFs), across the whole file system).
    pub fn set_fault(&self, fault: Option<SimFault>) {
        lock(&self.faults).set(fault);
    }

    /// How many mutating calls the file has seen, failed ones included: the `n` of the next call.
    pub fn mutations(&self) -> u64 {
        lock(&self.faults).mutations()
    }

    /// Whether a fault has fired.
    pub fn crashed(&self) -> bool {
        lock(&self.faults).crashed()
    }

    /// What readers see now.
    pub fn bytes(&self) -> Vec<u8> {
        self.lock().current.clone()
    }

    /// The bytes as of the last successful sync.
    pub fn durable_bytes(&self) -> Vec<u8> {
        self.lock().durable.clone()
    }

    /// Starts recording the ranges this file (and its clones) is asked to read ahead
    /// ([`ContainerFile::advise_willneed`], ROADMAP 15.2.49), dropping any recorded before: for tests of what a
    /// reader asks for. A simulated file reads nothing ahead.
    pub fn record_advice(&self) {
        *lock(&self.advised) = Some(Vec::new());
    }

    /// The `(offset, len)` ranges asked for since [`Self::record_advice`], in call order, and empties the record;
    /// empty when nothing records.
    pub fn take_advised(&self) -> Vec<(u64, u64)> {
        lock(&self.advised)
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The file a restart finds after a crash now: a new, independent, fully synced file with no fault armed.
    #[must_use]
    pub fn crash(&self, loss: CrashLoss) -> Self {
        Self::from_bytes(self.crash_image(loss))
    }

    /// The bytes a crash now leaves.
    pub(crate) fn crash_image(&self, loss: CrashLoss) -> Vec<u8> {
        let inner = self.lock();
        match loss {
            CrashLoss::All => inner.durable.clone(),
            CrashLoss::Nothing => inner.current.clone(),
            CrashLoss::Seeded(seed) => seeded_image(&inner, &Jitter::new(seed)),
        }
    }

    /// Counts a mutating call against the fault schedule (see [`Faults::begin`]).
    fn begin(&self) -> io::Result<bool> {
        lock(&self.faults).begin()
    }
}
/// `durable` plus a seeded subset of the pending changes, applied in call order.
fn seeded_image(inner: &Inner, rng: &Jitter) -> Vec<u8> {
    let coin = || rng.next_u64() & 1 == 1;
    let mut image = inner.durable.clone();
    for change in &inner.pending {
        match change {
            Pending::SetLen(len) => {
                if coin() {
                    image.resize(to_usize(*len), 0);
                }
            }
            Pending::Write { offset, data } => {
                let mut at = *offset;
                let mut rest = data.as_slice();
                while !rest.is_empty() {
                    // Up to the next sector boundary.
                    let room = SECTOR.saturating_sub(at % SECTOR);
                    let take = rest.len().min(to_usize(room));
                    let (piece, tail) = rest.split_at(take);
                    if coin() {
                        write_into(&mut image, at, piece);
                    }
                    at = at.saturating_add(u64_from_usize(take));
                    rest = tail;
                }
            }
        }
    }
    // The length may have reached the disk before the data did: lost sectors then read as zeros.
    if inner.current.len() > image.len() && coin() {
        image.resize(inner.current.len(), 0);
    }
    image
}

fn to_usize(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn write_into(image: &mut Vec<u8>, offset: u64, data: &[u8]) {
    let start = to_usize(offset);
    let end = start.saturating_add(data.len());
    if image.len() < end {
        image.resize(end, 0);
    }
    if let Some(dst) = image.get_mut(start..end) {
        dst.copy_from_slice(data);
    }
}

impl ContainerFile for SimFile {
    /// A clone: the same simulated file, faults included.
    fn try_clone_handle(&self) -> io::Result<Self> {
        Ok(self.clone())
    }

    fn file_len(&self) -> io::Result<u64> {
        Ok(u64_from_usize(self.lock().current.len()))
    }

    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let inner = self.lock();
        let start = usize::try_from(offset).map_err(|_| io::ErrorKind::UnexpectedEof)?;
        let src = start
            .checked_add(buf.len())
            .and_then(|end| inner.current.get(start..end))
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(src);
        Ok(())
    }

    /// Reads nothing ahead; records the range when [`SimFile::record_advice`] asked for that. It counts as no
    /// mutating call and meets no fault: a hint is not I/O a crash can cut.
    fn advise_willneed(&self, offset: u64, len: u64) {
        if let Some(advised) = lock(&self.advised).as_mut() {
            advised.push((offset, len));
        }
    }

    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        let mut inner = self.lock();
        let ok = self.begin()?;
        if offset
            .checked_add(u64_from_usize(buf.len()))
            .and_then(|end| usize::try_from(end).ok())
            .is_none()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        write_into(&mut inner.current, offset, buf);
        inner.pending.push(Pending::Write {
            offset,
            data: buf.to_vec(),
        });
        Faults::finish(ok)
    }

    fn sync_data(&self) -> io::Result<()> {
        let mut inner = self.lock();
        let ok = self.begin()?;
        let Inner {
            current, durable, ..
        } = &mut *inner;
        durable.clone_from(current);
        inner.pending.clear();
        Faults::finish(ok)
    }

    /// The same as `sync_data`: a `SimFile` models contents and length only, which `sync_data` already makes durable.
    fn sync_all(&self) -> io::Result<()> {
        self.sync_data()
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        let mut inner = self.lock();
        let ok = self.begin()?;
        let new_len = usize::try_from(len).map_err(|_| io::ErrorKind::InvalidInput)?;
        inner.current.resize(new_len, 0);
        inner.pending.push(Pending::SetLen(len));
        Faults::finish(ok)
    }

    /// Always granted: a `SimFile` has no other holder to exclude (its clones are the same handle, and a restart is a
    /// new file from [`SimFile::crash`]). [`SimFs`](crate::vfs::sim::SimFs) handles do exclude each other.
    fn try_lock(&self) -> io::Result<bool> {
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_see_unsynced_writes() {
        let f = SimFile::new();
        f.write_all_at(b"abc", 2).unwrap();
        assert_eq!(f.bytes(), b"\0\0abc");
        let mut buf = [0; 2];
        f.read_exact_at(&mut buf, 3).unwrap();
        assert_eq!(&buf, b"bc");
        assert_eq!(
            f.read_exact_at(&mut buf, 4).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(f.file_len().unwrap(), 5);
        assert_eq!(f.durable_bytes(), b"");
    }

    #[test]
    fn sync_makes_writes_and_truncation_durable() {
        let f = SimFile::new();
        f.write_all_at(b"abcdef", 0).unwrap();
        f.set_len(4).unwrap();
        f.sync_data().unwrap();
        assert_eq!(f.durable_bytes(), b"abcd");
        assert_eq!(f.crash(CrashLoss::All).bytes(), b"abcd");
        assert_eq!(f.mutations(), 3);
    }

    #[test]
    fn faults_are_sticky() {
        for (fault, applied) in [
            (SimFault::FailAt(1), false),
            (SimFault::ApplyThenFail(1), true),
        ] {
            let f = SimFile::new();
            f.set_fault(Some(fault));
            f.write_all_at(b"a", 0).unwrap();
            assert!(f.write_all_at(b"b", 1).is_err());
            assert!(f.crashed());
            assert_eq!(f.bytes().len(), if applied { 2 } else { 1 });
            assert!(f.sync_data().is_err());
            assert!(f.set_len(0).is_err());
            assert!(
                f.durable_bytes().is_empty(),
                "the failed sync made nothing durable"
            );
            // Reads still work: the image is what a crash would start from.
            assert_eq!(f.file_len().unwrap(), f.bytes().len() as u64);
        }
    }

    #[test]
    fn crash_images_are_independent_and_deterministic() {
        let f = SimFile::new();
        f.write_all_at(&[1; 600], 0).unwrap();
        f.sync_data().unwrap();
        f.write_all_at(&[2; 1500], 300).unwrap();
        f.set_len(1700).unwrap();
        let a = f.crash(CrashLoss::Seeded(7)).bytes();
        assert_eq!(a, f.crash(CrashLoss::Seeded(7)).bytes());
        let after = f.crash(CrashLoss::Nothing);
        after.write_all_at(b"x", 0).unwrap();
        assert_eq!(f.bytes()[0], 1, "a crash image does not share the file");
        assert_eq!(after.mutations(), 1);
    }

    #[test]
    fn seeded_crashes_keep_whole_sectors_of_old_or_new_data() {
        let f = SimFile::new();
        f.write_all_at(&[1; 1024], 0).unwrap();
        f.sync_data().unwrap();
        f.write_all_at(&[2; 1100], 200).unwrap(); // sectors 0 (part), 1, 2 (part)
        let mut seen = std::collections::HashSet::new();
        for seed in 0..64 {
            let img = f.crash(CrashLoss::Seeded(seed)).bytes();
            assert!(img.len() == 1024 || img.len() == 1300, "{}", img.len());
            // Each sector-aligned piece of the write is all old (1, or 0 past the synced end) or all new (2).
            for piece in [200..512, 512..1024, 1024..1300] {
                let Some(bytes) = img.get(piece.clone()) else {
                    continue;
                };
                let new = bytes.iter().all(|&b| b == 2);
                let old = bytes.iter().all(|&b| b == 1 || b == 0);
                assert!(new || old, "seed {seed} {piece:?}");
                seen.insert((piece.start, new));
            }
            assert!(img[..200].iter().all(|&b| b == 1));
        }
        assert_eq!(
            seen.len(),
            6,
            "every piece is both kept and lost by some seed"
        );
    }

    /// ROADMAP 15.2.49: the clones of a file record what they are asked to read ahead into one list, in call order,
    /// whether they were made before or after `record_advice`, and so does a second handle; taking the list through
    /// any of them empties it for all, and recording goes on. Before `record_advice` nothing is kept.
    #[test]
    fn clones_made_before_and_after_record_into_one_list() {
        let f = SimFile::new();
        let before = f.clone();
        before.advise_willneed(1, 2);
        f.advise_willneed(3, 4);
        assert!(f.take_advised().is_empty() && before.take_advised().is_empty());

        f.record_advice();
        let after = f.clone();
        let handle = f.try_clone_handle().unwrap();
        before.advise_willneed(10, 1);
        after.advise_willneed(20, 2);
        f.advise_willneed(30, 3);
        handle.advise_willneed(40, 4);
        // Exactly what was asked, also a range no file has: a simulated file checks nothing of a hint.
        after.advise_willneed(u64::MAX, u64::MAX);
        handle.advise_willneed(0, 0);
        assert_eq!(
            after.take_advised(),
            [
                (10, 1),
                (20, 2),
                (30, 3),
                (40, 4),
                (u64::MAX, u64::MAX),
                (0, 0)
            ]
        );
        for clone in [&f, &before, &after, &handle] {
            assert_eq!(clone.take_advised(), []);
        }
        before.advise_willneed(50, 5);
        assert_eq!(handle.take_advised(), [(50, 5)]);

        // Asked for again through a clone, the recording starts over for all.
        f.advise_willneed(60, 6);
        after.record_advice();
        before.advise_willneed(70, 7);
        assert_eq!(f.take_advised(), [(70, 7)]);
    }

    /// ROADMAP 15.2.49: a hint is not I/O a crash can cut. It changes neither the bytes nor the length, counts as no
    /// mutating call, uses up no armed fault, and is recorded even after the file crashed; a crash image is a new
    /// file that records nothing and shares no list.
    #[test]
    fn a_hint_is_no_mutation_and_meets_no_fault() {
        let f = SimFile::new();
        f.write_all_at(b"abcdef", 0).unwrap();
        f.sync_data().unwrap();
        f.record_advice();
        let mutations = f.mutations();
        f.set_fault(Some(SimFault::FailAt(mutations)));
        f.advise_willneed(0, 6);
        f.advise_willneed(4, 100);
        assert_eq!(f.mutations(), mutations);
        assert!(!f.crashed());
        assert_eq!(
            (f.bytes(), f.durable_bytes()),
            (b"abcdef".to_vec(), b"abcdef".to_vec())
        );
        assert_eq!(f.file_len().unwrap(), 6);
        // The fault is still armed for the next mutating call.
        assert!(f.write_all_at(b"x", 0).is_err());
        assert!(f.crashed());
        f.advise_willneed(1, 1);
        assert_eq!(f.take_advised(), [(0, 6), (4, 100), (1, 1)]);

        let image = f.crash(CrashLoss::Nothing);
        image.advise_willneed(2, 2);
        assert!(
            image.take_advised().is_empty(),
            "a crash image does not record"
        );
        image.record_advice();
        image.advise_willneed(3, 3);
        f.advise_willneed(5, 1);
        assert_eq!(image.take_advised(), [(3, 3)]);
        assert_eq!(f.take_advised(), [(5, 1)]);
    }
}
