//! The file operations a container needs, so tests can run it on a simulated file that crashes ([`super::sim`]).

use std::fs::File;
use std::io;

use crate::local::fs;

/// Positioned reads and writes, `fdatasync` and truncation: all a [`Container`](super::Container) asks of its file.
///
/// Implemented for [`File`] and for [`SimFile`](super::sim::SimFile). Every method takes `&self`, like the
/// positioned I/O of [`File`]; the container serializes its writes.
pub trait ContainerFile: Send + Sync + std::fmt::Debug {
    /// The file's current length.
    ///
    /// # Errors
    /// The OS error.
    fn file_len(&self) -> io::Result<u64>;

    /// Fills `buf` with the bytes at `offset`.
    ///
    /// # Errors
    /// [`io::ErrorKind::UnexpectedEof`] if the file ends first, or the OS error.
    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()>;

    /// Appends the `len` bytes at `offset` to `buf`, whose capacity the caller reserved for them. This default
    /// zero-fills them, then reads into them; a [`File`] on Unix reads into the spare capacity directly (ROADMAP
    /// 15.2.45).
    ///
    /// # Errors
    /// [`io::ErrorKind::UnexpectedEof`] if the file ends first, or the OS error; `buf` keeps its length then.
    fn append_exact_at(&self, buf: &mut Vec<u8>, len: usize, offset: u64) -> io::Result<()> {
        let start = buf.len();
        let end = start
            .checked_add(len)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        buf.resize(end, 0);
        let read = match buf.get_mut(start..) {
            Some(tail) => self.read_exact_at(tail, offset),
            None => Err(io::ErrorKind::InvalidInput.into()),
        };
        if read.is_err() {
            buf.truncate(start);
        }
        read
    }

    /// Asks for the `len` bytes at `offset` to be read ahead of the reads that will want them, without waiting for
    /// them (SPEC §10.6, ROADMAP 15.2.49): a hint, which changes no read's result and is never an error. The default
    /// gives none; a [`File`] asks the kernel where the platform can (Linux and Android, ADR-0021 amended).
    fn advise_willneed(&self, _offset: u64, _len: u64) {}

    /// Writes all of `buf` at `offset`, growing the file if needed. Not durable until [`sync_data`](Self::sync_data).
    ///
    /// # Errors
    /// The OS error; part of `buf` may have been written.
    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()>;

    /// Makes every completed write and length change durable (`fdatasync`).
    ///
    /// # Errors
    /// The OS error. What reached the disk is then unknown, and repeating the call proves nothing: the OS may have
    /// dropped the unwritten data.
    fn sync_data(&self) -> io::Result<()>;

    /// Like [`sync_data`](Self::sync_data), and also makes the file's metadata (timestamps) durable (`fsync`, SPEC
    /// §4.5.2). The local backend uses it for new objects. Required, so each implementation states what it guarantees.
    ///
    /// # Errors
    /// As [`sync_data`](Self::sync_data).
    fn sync_all(&self) -> io::Result<()>;

    /// Truncates or extends the file to `len` bytes. Not durable until [`sync_data`](Self::sync_data).
    ///
    /// # Errors
    /// The OS error.
    fn set_len(&self, len: u64) -> io::Result<()>;

    /// Takes the exclusive writer lock without waiting: `Ok(false)` if another handle holds it, in this process or
    /// another. The lock lasts until [`unlock`](Self::unlock), or until every descriptor duplicated or inherited
    /// from this one is closed. Closing this handle alone does not release it while a `fork` still holds a copy
    /// (SPEC §4.5.1).
    ///
    /// # Errors
    /// The OS error.
    fn try_lock(&self) -> io::Result<bool>;

    /// Releases the lock [`try_lock`](Self::try_lock) took, including while another descriptor duplicated or
    /// inherited from this one is still open.
    ///
    /// The default does nothing. A simulated file with no lock of its own, and a wrapper around one, keep that:
    /// their [`Drop`] releases what they track, and they have no duplicated descriptor to outlive it.
    ///
    /// # Errors
    /// The OS error. Unlocking a handle that holds no lock may succeed or fail, depending on the platform, so
    /// callers unlock only a handle they locked.
    fn unlock(&self) -> io::Result<()> {
        Ok(())
    }

    /// Whether [`try_lock`](Self::try_lock) excludes other handles of this process too. Where a lock belongs to the
    /// process instead (`flock` emulated with POSIX locks: Linux NFS, some FUSE and CIFS mounts), a listing or sweep in
    /// the writer's process takes a lock the writer holds, and closing any descriptor of the file drops it, so a
    /// held lock proves nothing (ADR-0019). Defaults to `true`, as for simulated files.
    fn locks_per_handle(&self) -> bool {
        true
    }

    /// Another handle on the same file, for a read-only open of it beside this one
    /// ([`Container::reopen_read_only`](super::Container::reopen_read_only), ROADMAP 6.6.6). It takes no lock. The
    /// default reports [`io::ErrorKind::Unsupported`].
    ///
    /// # Errors
    /// The OS error, or [`io::ErrorKind::Unsupported`].
    fn try_clone_handle(&self) -> io::Result<Self>
    where
        Self: Sized,
    {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl ContainerFile for File {
    /// [`File::try_clone`]: a duplicated descriptor, which shares this one's open file description. A `flock` belongs
    /// to the description, so a clone of a [`Mode::ReadWrite`](super::Mode::ReadWrite) container's file shares the
    /// writer's lock: it is released only once the clone (and the old state holding it) drops too.
    fn try_clone_handle(&self) -> io::Result<Self> {
        self.try_clone()
    }

    fn file_len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        fs::read_exact_at(self, buf, offset)
    }

    /// Unix: `pread` straight into the spare capacity, without zero-filling it first ([`fs::append_exact_at`]). Other
    /// platforms keep the zero-filling default.
    #[cfg(unix)]
    fn append_exact_at(&self, buf: &mut Vec<u8>, len: usize, offset: u64) -> io::Result<()> {
        fs::append_exact_at(self, buf, len, offset)
    }

    /// `posix_fadvise(WILLNEED)` on Linux and Android, nothing elsewhere ([`crate::sys::advise_willneed`]). Whether
    /// the kernel took the hint is not reported: the read that follows reads the bytes either way.
    fn advise_willneed(&self, offset: u64, len: u64) {
        crate::sys::advise_willneed(self, offset, len);
    }

    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        fs::write_all_at(self, buf, offset)
    }

    fn sync_data(&self) -> io::Result<()> {
        File::sync_data(self)
    }

    fn sync_all(&self) -> io::Result<()> {
        File::sync_all(self)
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        File::set_len(self, len)
    }

    /// An advisory `flock` on Unix.
    #[cfg(not(windows))]
    fn try_lock(&self) -> io::Result<bool> {
        match File::try_lock(self) {
            Ok(()) => Ok(true),
            Err(std::fs::TryLockError::WouldBlock) => Ok(false),
            Err(std::fs::TryLockError::Error(err)) => Err(err),
        }
    }

    /// `flock(LOCK_UN)` on Unix, `UnlockFileEx` on Windows. One call releases the lock for every descriptor that
    /// shares this open file description, which `close` does not do while any of them is still open.
    fn unlock(&self) -> io::Result<()> {
        File::unlock(self)
    }

    /// Only known on a local disk file system (ADR-0021): anywhere else, or if the file system cannot be queried,
    /// `false`, so a sweep does not trust the lock.
    #[cfg(not(windows))]
    fn locks_per_handle(&self) -> bool {
        crate::sys::is_local_disk(self).unwrap_or(false)
    }

    /// Unsupported on Windows: `LockFileEx` locks are mandatory, so a lock on the container would keep readers out.
    /// [`Container::create`](super::Container::create) and [`Container::open`](super::Container::open) lock a
    /// `<name>.persia.lock` file next to it instead (SPEC §4.5.1); `create_on`, `open_on` (read-write) and
    /// `compact_into` with a bare [`File`] fail rather than run unlocked.
    #[cfg(windows)]
    fn try_lock(&self) -> io::Result<bool> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "on Windows a container's writer lock is <name>.persia.lock beside it: use Container::create or open",
        ))
    }
}
