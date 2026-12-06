//! Platform file operations the standard library spells differently per OS (SPEC §4.5.2 documents them), shared
//! by the local backend and the container adapter.

use std::fs::File;
use std::io;
use std::path::Path;

/// Makes the entries of directory `dir` durable: a created, renamed or linked name survives a machine crash.
///
/// # Errors
/// The OS error from opening or syncing the directory.
#[cfg(unix)]
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Windows: `FlushFileBuffers` on a directory handle, which needs `FILE_FLAG_BACKUP_SEMANTICS` to open a directory and
/// write access to flush it (SPEC §4.5.2, ROADMAP 2.4.8).
#[cfg(windows)]
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)?
        .sync_all()
}

/// Neither Unix nor Windows: no directory sync is known.
#[cfg(not(any(unix, windows)))]
#[allow(clippy::unnecessary_wraps)] // same signature as the other versions
pub(crate) fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

/// Fills `buf` from `file` at `offset` without moving a shared cursor (`pread`), so concurrent readers of one file
/// need no lock.
///
/// # Errors
/// [`io::ErrorKind::UnexpectedEof`] if the file ends first, or the OS error.
#[cfg(unix)]
pub(crate) fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Fills `buf` from `file` at `offset` (`ReadFile` with an offset); the file cursor moves, but every read here passes
/// its own offset.
///
/// # Errors
/// [`io::ErrorKind::UnexpectedEof`] if the file ends first, or the OS error.
#[cfg(windows)]
pub(crate) fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = buf.get_mut(n..).unwrap_or_default();
                offset = offset
                    .checked_add(u64::try_from(n).unwrap_or(u64::MAX))
                    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// Appends the `len` bytes of `file` at `offset` to `buf` without zero-filling them first (`pread` into its spare
/// capacity, [`crate::sys::pread_append`]; ROADMAP 15.2.45), and like [`read_exact_at`] without moving a shared
/// cursor.
///
/// # Errors
/// [`io::ErrorKind::UnexpectedEof`] if the file ends first, or the OS error; `buf` keeps its length then.
#[cfg(unix)]
pub(crate) fn append_exact_at(
    file: &File,
    buf: &mut Vec<u8>,
    len: usize,
    offset: u64,
) -> io::Result<()> {
    crate::sys::pread_append(file, buf, len, offset)
}

/// Writes all of `buf` to `file` at `offset` (`pwrite`), without moving a shared cursor.
///
/// # Errors
/// The OS error; part of `buf` may have been written.
#[cfg(unix)]
pub(crate) fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, buf, offset)
}

/// Writes all of `buf` to `file` at `offset` (`WriteFile` with an offset); every write here passes its own offset.
///
/// # Errors
/// The OS error; part of `buf` may have been written.
#[cfg(windows)]
pub(crate) fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_write(buf, offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                buf = buf.get(n..).unwrap_or_default();
                offset = offset
                    .checked_add(u64::try_from(n).unwrap_or(u64::MAX))
                    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// The directory to sync for an entry of `path`: its parent, or the current directory for a relative single name.
pub(crate) fn parent_or_cwd(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SPEC §4.5.2: a directory sync works on every platform CI runs (Linux, macOS, Windows), after creating,
    /// renaming and removing entries; a missing directory is an error, never a silent success.
    #[test]
    fn directories_can_be_synced() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), b"x").unwrap();
        sync_dir(dir.path()).unwrap();
        std::fs::rename(dir.path().join("a"), dir.path().join("b")).unwrap();
        sync_dir(dir.path()).unwrap();
        std::fs::remove_file(dir.path().join("b")).unwrap();
        sync_dir(dir.path()).unwrap();
        assert!(sync_dir(&dir.path().join("missing")).is_err());
    }

    /// SPEC §4.5.2: `sync_data` and `sync_all` succeed on a regular file (`F_FULLFSYNC` on macOS, `FlushFileBuffers`
    /// on Windows, `fdatasync` / `fsync` elsewhere).
    #[test]
    fn files_can_be_synced() {
        let dir = tempfile::tempdir().unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.path().join("f"))
            .unwrap();
        write_all_at(&file, b"data", 0).unwrap();
        file.sync_data().unwrap();
        file.sync_all().unwrap();
        let mut buf = [0; 4];
        read_exact_at(&file, &mut buf, 0).unwrap();
        assert_eq!(&buf, b"data");
    }

    /// A file of `len` bytes, byte `i` a function of `i`, and those bytes.
    #[cfg(unix)]
    fn pattern_file(len: usize) -> (tempfile::TempDir, File, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let bytes: Vec<u8> = (0..len)
            .map(|i| u8::try_from((i * 7 + i / 251) % 251).unwrap())
            .collect();
        std::fs::write(dir.path().join("f"), &bytes).unwrap();
        let file = File::open(dir.path().join("f")).unwrap();
        (dir, file, bytes)
    }

    /// ROADMAP 15.2.45: `append_exact_at` reads what `read_exact_at` reads, appended after what `buf` holds; a range
    /// past the end is `UnexpectedEof` and leaves `buf` as it was.
    #[cfg(unix)]
    #[test]
    fn appending_reads_what_a_positioned_read_reads() {
        let len = (1 << 20) + 123;
        let (_dir, file, bytes) = pattern_file(len);
        for (offset, n) in [
            (0, 0),
            (0, 10),
            (100, 5000),
            (len - 10, 10),
            (0, len),
            (len, 0),
        ] {
            let mut buf = b"xy".to_vec();
            buf.reserve_exact(n);
            append_exact_at(&file, &mut buf, n, offset as u64).unwrap();
            let mut want = vec![0; n];
            read_exact_at(&file, &mut want, offset as u64).unwrap();
            assert_eq!(&buf[..2], b"xy", "{offset} {n}");
            assert_eq!(&buf[2..], &want[..], "{offset} {n}");
            assert_eq!(&buf[2..], &bytes[offset..offset + n], "{offset} {n}");
        }
        for (offset, n) in [(len - 5, 10), (len, 1), (len + 100, 1)] {
            let mut buf = b"xy".to_vec();
            let err = append_exact_at(&file, &mut buf, n, offset as u64).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof, "{offset} {n}");
            assert_eq!(buf, b"xy", "{offset} {n}");
        }
    }

    /// ROADMAP 15.2.45: `append_exact_at` leaves the cursor of the file, and of a clone sharing it, where it was: a
    /// caller's own clone of a container's file, or a forked process holding it, never sees it move.
    #[cfg(unix)]
    #[test]
    fn appending_moves_no_cursor() {
        use std::io::{Seek, SeekFrom};
        let (_dir, file, bytes) = pattern_file(1 << 16);
        let mut clone = file.try_clone().unwrap();
        clone.seek(SeekFrom::Start(123)).unwrap();
        let mut buf = Vec::new();
        append_exact_at(&file, &mut buf, 4096, 40_000).unwrap();
        append_exact_at(&clone, &mut buf, 10, 7).unwrap();
        assert_eq!(&buf[..4096], &bytes[40_000..44_096]);
        assert_eq!(&buf[4096..], &bytes[7..17]);
        assert_eq!(clone.stream_position().unwrap(), 123);
        assert_eq!((&file).stream_position().unwrap(), 123);
    }

    /// ROADMAP 15.2.45: threads reading through one handle and through its clones each get the range they asked for
    /// (`pread` passes its own offset: no cursor, no lock).
    #[cfg(unix)]
    #[test]
    fn concurrent_appends_each_read_their_own_range() {
        let len = 1 << 20;
        let (_dir, file, bytes) = pattern_file(len);
        let clones: Vec<File> = (0..4).map(|_| file.try_clone().unwrap()).collect();
        std::thread::scope(|s| {
            for t in 0..8_u64 {
                let (file, bytes) = (
                    if t % 2 == 0 {
                        &file
                    } else {
                        &clones[(t / 2) as usize]
                    },
                    &bytes,
                );
                s.spawn(move || {
                    // xorshift64*, seeded per thread.
                    let mut x = 0x1521_5245 ^ (t + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    for _ in 0..400 {
                        x ^= x >> 12;
                        x ^= x << 25;
                        x ^= x >> 27;
                        let r =
                            usize::try_from(x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16).unwrap();
                        let offset = r % len;
                        let n = (r / len) % (64 << 10).min(len - offset);
                        let mut buf = Vec::with_capacity(n);
                        append_exact_at(file, &mut buf, n, offset as u64).unwrap();
                        assert!(buf == bytes[offset..offset + n], "thread {t}: {offset} {n}");
                    }
                });
            }
        });
    }
}
