//! Operating-system calls the standard library does not expose (ADR-0021): whether an open file lives on a local disk
//! file system (ROADMAP 2.3.10, for the automatic choice of mapped reads, ADR-0017), and on Windows a file's identity
//! (2.4.18, for "the path still names this file", SPEC §4.5.1); and on Unix a positioned read into a vector's spare
//! capacity (ROADMAP 15.2.45, for a segment frame read without zero-filling its buffer first), and on Linux and Android
//! a hint to read a range of a file ahead (ROADMAP 15.2.49, for the blocks a search or an open is about to read). Besides
//! `container::mapped`, the only module of this crate with `unsafe` code; every call states why it is sound.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;

/// Whether `file` is on a local disk file system, where a mapping's page faults read a local device: Linux ext2-4,
/// XFS, Btrfs, F2FS, ZFS, bcachefs, JFS, `ReiserFS`, NILFS, tmpfs and ramfs; macOS volumes flagged `MNT_LOCAL` that
/// are not FUSE, FAT or exFAT; Windows fixed and RAM disks. Everything else is not: network and FUSE file systems,
/// overlayfs (its layers may be remote), removable media (Windows; Linux cannot tell, so FAT and exFAT, mostly
/// removable, are excluded), and every file system of an operating system not listed here.
pub(crate) fn is_local_disk(file: &File) -> io::Result<bool> {
    imp::is_local_disk(file)
}

/// The identity of `file` on Windows: its volume serial number and file id. Two handles name the same file exactly
/// when their identities are equal.
#[cfg(windows)]
pub(crate) fn file_id(file: &File) -> io::Result<(u64, [u8; 16])> {
    imp::file_id(file)
}

/// Appends the `len` bytes of `file` at `offset` to `buf` with `pread`, straight into its spare capacity (ROADMAP
/// 15.2.45, ADR-0021 amended). A whole segment frame is tens of MB, and zero-filling its buffer before reading into it
/// cost a cold open of the 200k index 19 ms. The standard library has no positional read into uninitialized memory
/// (`FileExt::read_buf_at` is unstable), and a seek followed by a read would move the descriptor's cursor, which a
/// caller's clone of the file or a forked process may share.
///
/// # Errors
/// [`io::ErrorKind::UnexpectedEof`] if the file ends first, [`io::ErrorKind::OutOfMemory`] if `buf` cannot grow by
/// `len`, or the OS error; `buf` keeps its length then.
#[cfg(unix)]
pub(crate) fn pread_append(
    file: &File,
    buf: &mut Vec<u8>,
    len: usize,
    offset: u64,
) -> io::Result<()> {
    let start = buf.len();
    let read = pread_into_spare(file, buf, len, offset);
    if read.is_err() {
        buf.truncate(start);
    }
    read
}

#[cfg(unix)]
fn pread_into_spare(file: &File, buf: &mut Vec<u8>, len: usize, offset: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // Linux reads at most this much per call; asking for more is fine, but the count must fit an `isize`.
    const MAX_READ: usize = 0x7fff_f000;
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    // 32-bit Linux and Android have a 32-bit `off_t` (`libc::pread` is the 32-bit-offset call there): a range that
    // ends past it is read the zero-filling way, through std, whose positioned read uses `pread64`.
    let end = u64::try_from(len)
        .ok()
        .and_then(|l| offset.checked_add(l))
        .ok_or_else(invalid)?;
    if libc::off_t::try_from(end).is_err() {
        return zero_filled(file, buf, len, offset);
    }
    buf.try_reserve_exact(len)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    let mut done = 0_usize;
    while done < len {
        let at = u64::try_from(done)
            .ok()
            .and_then(|d| offset.checked_add(d))
            .and_then(|at| libc::off_t::try_from(at).ok())
            .ok_or_else(invalid)?;
        let spare = buf.spare_capacity_mut();
        let want = len.saturating_sub(done).min(spare.len()).min(MAX_READ);
        // SAFETY: `spare` is `buf`'s spare capacity, valid for writes of `spare.len()` bytes for as long as `buf` is
        // borrowed here, and `want <= spare.len()`: `pread` writes at most `want` bytes there and returns how many,
        // or -1. Uninitialized bytes are fine to write into, and nothing reads them.
        let n = unsafe { libc::pread(file.as_raw_fd(), spare.as_mut_ptr().cast(), want, at) };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        let n = usize::try_from(n)
            .ok()
            .filter(|&n| n <= want)
            .ok_or_else(invalid)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let new_len = buf.len().checked_add(n).ok_or_else(invalid)?;
        // SAFETY: `pread` initialized the first `n` bytes of the spare capacity (`n <= want <= spare.len()`), so the
        // bytes up to `new_len` are initialized and within the capacity.
        unsafe { buf.set_len(new_len) };
        done = done.checked_add(n).ok_or_else(invalid)?;
    }
    Ok(())
}

/// Appends the `len` bytes at `offset` to `buf` by zero-filling them, then reading into them with std's positioned
/// read: [`pread_into_spare`] for a range past the platform's `off_t`.
#[cfg(unix)]
fn zero_filled(file: &File, buf: &mut Vec<u8>, len: usize, offset: u64) -> io::Result<()> {
    let start = buf.len();
    let end = start
        .checked_add(len)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    buf.try_reserve_exact(len)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    buf.resize(end, 0);
    match buf.get_mut(start..) {
        Some(tail) => std::os::unix::fs::FileExt::read_exact_at(file, tail, offset),
        None => Err(io::ErrorKind::InvalidInput.into()),
    }
}

/// Asks the kernel to read the `len` bytes of `file` at `offset` into the page cache ahead of the reads that will
/// want them (`posix_fadvise(POSIX_FADV_WILLNEED)`; ROADMAP 15.2.49, ADR-0021 amended), without waiting for them:
/// a search or an open that knows the blocks it is about to read asks for all of them, so the disk works on them
/// together instead of one read after another (SPEC §10.6). The standard library has no such call. Whether the
/// kernel took the hint: `false` on Linux and Android when it refused it or when `offset` or `len` does not fit the
/// platform's `off_t`, and always `false` elsewhere, where there is no hint to give. A hint is never an error: the
/// read that follows reads the bytes as it would have. Nor is a taken hint a promise: Linux cuts one request to the
/// larger of the device's I/O size and its read-ahead window and still reports success, so of a range longer than
/// that only the start is read ahead.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn advise_willneed(file: &File, offset: u64, len: u64) -> bool {
    use std::os::fd::AsRawFd;
    let (Ok(offset), Ok(len)) = (libc::off_t::try_from(offset), libc::off_t::try_from(len)) else {
        return false;
    };
    // A length of 0 would mean "to the end of the file" (POSIX): nothing asked for is nothing to read.
    if len == 0 {
        return false;
    }
    // SAFETY: a system call on a descriptor `file` owns and keeps open for the call; it takes no pointer, so it
    // reads and writes no memory of this process, and it moves no cursor.
    let errno =
        unsafe { libc::posix_fadvise(file.as_raw_fd(), offset, len, libc::POSIX_FADV_WILLNEED) };
    errno == 0
}

/// No hint on this platform (ADR-0021 amended): macOS has `fcntl(F_RDADVISE)` and Windows nothing for a file handle;
/// reads there are as they were.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(crate) fn advise_willneed(_file: &File, _offset: u64, _len: u64) -> bool {
    false
}

/// Removes the `\\?\` prefix of a path when a drive letter follows (`\\?\C:\x` → `C:\x`), as `GetDriveTypeW` wants a
/// plain root; any other form (`\\?\UNC\…`, a volume GUID path) is left as is.
#[cfg(any(windows, test))]
fn strip_dos_prefix(path: &mut Vec<u16>) {
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    let drive_colon = path.get(prefix.len().saturating_add(1)) == Some(&u16::from(b':'));
    let letter = path
        .get(prefix.len())
        .is_some_and(|&c| u8::try_from(c).is_ok_and(|c| c.is_ascii_alphabetic()));
    if path.starts_with(&prefix) && letter && drive_colon {
        path.drain(..prefix.len());
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod imp {
    use std::fs::File;
    use std::io;
    use std::mem::MaybeUninit;
    use std::os::fd::AsRawFd;

    /// `f_type` magic numbers of local disk file systems (`linux/magic.h`).
    const LOCAL: [u32; 11] = [
        0xEF53,      // ext2, ext3, ext4
        0x5846_5342, // XFS
        0x9123_683E, // Btrfs
        0xF2F5_2010, // F2FS
        0x2FC1_2FC1, // ZFS
        0xCA45_1A4E, // bcachefs
        0x3153_464A, // JFS
        0x5265_4973, // ReiserFS
        0x3434,      // NILFS
        0x0102_1994, // tmpfs
        0x8584_58F6, // ramfs
    ];

    pub(super) fn is_local_disk(file: &File) -> io::Result<bool> {
        let mut st = MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `fstatfs` writes one `statfs` through the pointer, which is valid for writes of that size and
        // alignment, and only reads the descriptor, which `file` keeps open for the duration of the call.
        let rc = unsafe { libc::fstatfs(file.as_raw_fd(), st.as_mut_ptr()) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fstatfs` returned 0, so it filled the whole struct.
        let st = unsafe { st.assume_init() };
        // `f_type`'s integer type depends on the architecture; the magic numbers are its low 32 bits.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::as_conversions
        )]
        let magic = st.f_type as u32;
        Ok(is_local_type(magic))
    }

    /// Whether `f_type` names a local disk file system.
    fn is_local_type(magic: u32) -> bool {
        LOCAL.contains(&magic)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn the_table_never_counts_a_network_or_fuse_type() {
            // NFS, SMB, CIFS, SMB2, FUSE, 9p, Ceph, and FAT and exFAT (mostly removable).
            for other in [
                0x6969,
                0x517B,
                0xFF53_4D42,
                0xFE53_4D42,
                0x6573_5546,
                0x0102_1997,
                0x00C3_6400,
                0x4D44,
                0x2011_BAB0,
                0x794C_7630, // overlayfs: its layers may sit on NFS or FUSE
            ] {
                assert!(!super::LOCAL.contains(&other), "{other:#x}");
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::fs::File;
    use std::io;
    use std::mem::MaybeUninit;
    use std::os::fd::AsRawFd;

    pub(super) fn is_local_disk(file: &File) -> io::Result<bool> {
        let mut st = MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: as on Linux: one `statfs` written through a valid pointer, the descriptor open for the call.
        let rc = unsafe { libc::fstatfs(file.as_raw_fd(), st.as_mut_ptr()) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fstatfs` returned 0, so it filled the whole struct.
        let st = unsafe { st.assume_init() };
        let local = u32::try_from(libc::MNT_LOCAL).is_ok_and(|flag| st.f_flags & flag != 0);
        // macFUSE volumes may claim to be local; their pages come from a user-space process. FAT and exFAT are mostly
        // removable media (SD cards, USB sticks), which `MNT_LOCAL` does not exclude, as on Linux.
        let name: Vec<u8> = st
            .f_fstypename
            .iter()
            .take_while(|&&c| c != 0)
            .map(|c| c.to_ne_bytes()[0])
            .collect();
        let excluded = [&b"macfuse"[..], b"osxfuse", b"fuse", b"msdos", b"exfat"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        Ok(local && !excluded)
    }
}

#[cfg(windows)]
mod imp {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FILE_NAME_NORMALIZED, FileIdInfo, GetDriveTypeW,
        GetFileInformationByHandle, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
        GetVolumePathNameW, VOLUME_NAME_DOS,
    };
    use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK};

    fn handle(file: &File) -> HANDLE {
        file.as_raw_handle()
    }

    fn len_u32(len: usize) -> io::Result<u32> {
        u32::try_from(len).map_err(|_| io::Error::other("buffer too large for a Windows call"))
    }

    /// The file's final path, NUL-terminated, without a `\\?\` prefix before a drive letter.
    fn final_path(file: &File) -> io::Result<Vec<u16>> {
        // Windows paths are at most 32767 units; a few doublings reach that from 512.
        let mut buf = vec![0_u16; 512];
        for _ in 0..8 {
            let cap = len_u32(buf.len())?;
            // SAFETY: the handle stays open for the call (`file` is borrowed), and `buf` is valid for writes of `cap`
            // UTF-16 units; the call writes at most that many, NUL included.
            let n = unsafe {
                GetFinalPathNameByHandleW(
                    handle(file),
                    buf.as_mut_ptr(),
                    cap,
                    FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
                )
            };
            let n = usize::try_from(n).map_err(|_| io::Error::other("path length"))?;
            if n == 0 {
                return Err(io::Error::last_os_error());
            }
            if n < buf.len() {
                // Success: `n` units, without the NUL that follows them.
                buf.truncate(n);
                super::strip_dos_prefix(&mut buf);
                buf.push(0);
                return Ok(buf);
            }
            // Too small: `n` is the length needed, NUL included. Grow at least twofold, so the loop ends even if a
            // call ever reported exactly the buffer's length.
            buf.resize(n.max(buf.len().saturating_mul(2)), 0);
        }
        Err(io::Error::other(
            "the file's path is longer than Windows allows",
        ))
    }

    pub(super) fn is_local_disk(file: &File) -> io::Result<bool> {
        let path = final_path(file)?;
        // The volume path is a prefix of the path, plus at most a trailing backslash and the NUL.
        let mut root = vec![0_u16; path.len().saturating_add(2)];
        let cap = len_u32(root.len())?;
        // SAFETY: `path` is NUL-terminated (`final_path`), and `root` is valid for writes of `cap` units.
        let ok = unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), cap) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `GetVolumePathNameW` succeeded, so `root` holds a NUL-terminated path within its length.
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        Ok(matches!(kind, DRIVE_FIXED | DRIVE_RAMDISK))
    }

    pub(super) fn file_id(file: &File) -> io::Result<(u64, [u8; 16])> {
        let (volume, id) = raw_file_id(file)?;
        // Some SMB servers report zeros: every file would then look like every other.
        if volume == 0 && id == [0; 16] {
            return Err(io::Error::other("the file system reports no file identity"));
        }
        Ok((volume, id))
    }

    /// Errors of `FileIdInfo` on a file system without 128-bit ids: `ERROR_INVALID_FUNCTION`, `ERROR_NOT_SUPPORTED`,
    /// `ERROR_INVALID_PARAMETER`.
    const UNSUPPORTED: [i32; 3] = [1, 50, 87];

    fn raw_file_id(file: &File) -> io::Result<(u64, [u8; 16])> {
        let mut info = FILE_ID_INFO::default();
        let size = len_u32(size_of::<FILE_ID_INFO>())?;
        // SAFETY: the handle stays open for the call, and `info` is a `FILE_ID_INFO`, the type `FileIdInfo` writes,
        // of exactly `size` bytes.
        let ok = unsafe {
            GetFileInformationByHandleEx(handle(file), FileIdInfo, (&raw mut info).cast(), size)
        };
        if ok != 0 {
            return Ok((info.VolumeSerialNumber, info.FileId.Identifier));
        }
        // Only where the file system has no 128-bit ids (FAT, exFAT): any other failure is an error, never a switch to
        // the 64-bit form, which would compare unequal to the other handle's 128-bit id.
        let err = io::Error::last_os_error();
        if !err
            .raw_os_error()
            .is_some_and(|code| UNSUPPORTED.contains(&code))
        {
            return Err(err);
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle stays open for the call, and `info` is valid for writes of the struct the call fills.
        let ok = unsafe { GetFileInformationByHandle(handle(file), &raw mut info) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        let mut id = [0; 16];
        if let Some(low) = id.get_mut(..8) {
            low.copy_from_slice(&index.to_le_bytes());
        }
        Ok((u64::from(info.dwVolumeSerialNumber), id))
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
mod imp {
    use std::fs::File;
    use std::io;

    /// Not detected here: never local, so mapped reads stay opt-in.
    pub(super) fn is_local_disk(_file: &File) -> io::Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::is_local_disk;

    /// ROADMAP 15.2.45: the `pread` into spare capacity and the zero-filling fallback (for ranges past a 32-bit
    /// `off_t`) append the same bytes after what the vector holds, and both report a range past the end as
    /// `UnexpectedEof` without changing the vector.
    #[cfg(unix)]
    #[test]
    fn both_reads_append_the_same_bytes() {
        let bytes: Vec<u8> = (0..70_000_u32)
            .map(|i| u8::try_from(i % 253).unwrap())
            .collect();
        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &bytes).unwrap();
        for (offset, len) in [(0, 0), (0, 70_000), (12_345, 4_321), (69_999, 1)] {
            let (mut a, mut b) = (b"ab".to_vec(), b"ab".to_vec());
            super::pread_append(&file, &mut a, len, offset as u64).unwrap();
            super::zero_filled(&file, &mut b, len, offset as u64).unwrap();
            assert_eq!(a, b, "{offset} {len}");
            assert_eq!(&a[2..], &bytes[offset..offset + len], "{offset} {len}");
        }
        let mut a = b"ab".to_vec();
        let err = super::pread_append(&file, &mut a, 10, 69_995).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
        assert_eq!(a, b"ab");
    }

    /// ROADMAP 15.2.49: the kernel takes a hint for a range of a file, for a range past its end and for one that
    /// starts past it (it reads what there is); it gives none for an empty range or one whose end no `off_t` holds;
    /// and a hint changes neither the file nor a later read.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_hint_is_taken_for_any_range_and_changes_nothing() {
        let bytes: Vec<u8> = (0..70_000_u32)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &bytes).unwrap();
        for (offset, len) in [
            (0, 70_000),
            (4_096, 16_400),
            (69_999, 1),
            (60_000, 1 << 20),
            (1 << 30, 4_096),
        ] {
            assert!(super::advise_willneed(&file, offset, len), "{offset} {len}");
        }
        assert!(!super::advise_willneed(&file, 0, 0));
        assert!(!super::advise_willneed(&file, 100, 0));
        assert!(!super::advise_willneed(&file, u64::MAX, 1));
        assert!(!super::advise_willneed(&file, 0, u64::MAX));
        let mut read = Vec::new();
        super::pread_append(&file, &mut read, 70_000, 0).unwrap();
        assert_eq!(read, bytes);
        assert_eq!(file.metadata().unwrap().len(), 70_000);
    }

    /// ROADMAP 15.2.49: a hint for a descriptor the kernel cannot read ahead on (a pipe) is refused, and that is
    /// not an error of anything.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_hint_the_kernel_refuses_reports_false() {
        let (reader, _writer) = std::io::pipe().unwrap();
        let file = std::fs::File::from(std::os::fd::OwnedFd::from(reader));
        assert!(!super::advise_willneed(&file, 0, 4_096));
    }

    /// ROADMAP 15.2.49: where the platform has no such call there is no hint (ADR-0021 amended).
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    #[test]
    fn no_hint_on_this_platform() {
        let file = tempfile::tempfile().unwrap();
        assert!(!super::advise_willneed(&file, 0, 4_096));
    }

    /// The temporary directory is on a local disk on every CI platform (ext4 on Linux, APFS on macOS, NTFS on Windows).
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn a_temporary_file_is_on_a_local_disk() {
        let file = tempfile::tempfile().unwrap();
        assert!(is_local_disk(&file).unwrap());
    }

    /// procfs is not a disk; tmpfs (`/dev/shm`) counts as local memory.
    #[cfg(target_os = "linux")]
    #[test]
    fn procfs_is_not_a_local_disk_and_tmpfs_is() {
        let proc = std::fs::File::open("/proc/self/status").unwrap();
        assert!(!is_local_disk(&proc).unwrap());
        if let Ok(shm) = tempfile::tempfile_in("/dev/shm") {
            assert!(is_local_disk(&shm).unwrap());
        }
    }
}

#[cfg(test)]
mod prefix_tests {
    use super::strip_dos_prefix;

    fn stripped(s: &str) -> String {
        let mut v: Vec<u16> = s.encode_utf16().collect();
        strip_dos_prefix(&mut v);
        String::from_utf16(&v).unwrap()
    }

    #[test]
    fn only_a_drive_letter_path_loses_its_prefix() {
        assert_eq!(stripped(r"\\?\C:\db\app.persia"), r"C:\db\app.persia");
        assert_eq!(stripped(r"\\?\z:\"), r"z:\");
        for kept in [
            r"\\?\UNC\server\share\app.persia",
            r"\\?\Volume{0123}\app.persia",
            r"\\?\",
            r"\\?\C",
            r"\\?\1:\x",
            r"C:\db",
            "",
        ] {
            assert_eq!(stripped(kept), kept);
        }
    }
}
