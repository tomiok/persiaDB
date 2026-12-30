//! A committed frame's payload read by ranges instead of whole (SPEC §8.7.1, ROADMAP 15.2.43, ADR-0073).
//!
//! A database opens a committed `Segment` frame without reading it whole: [`Container::frame_ranges`] reads the
//! frame's 24-byte header and checks it against what the manifest says the frame is (the frame magic, the kind,
//! `flags` 0, and the payload length, so the total length too). Each of these is an equality with checksummed manifest
//! data, so the header is trusted without the frame CRC, which covers the whole frame. The segment then reads the
//! ranges of the payload it needs through the returned [`FrameRanges`], and each range it interprets is covered by an
//! inner checksum of the segment (SPEC §5). The frame CRC is checked by verification ([`FrameRanges::read_whole`]).
//!
//! A [`FrameRanges`] outlives the container that made it: it holds a second handle on the file, made once per
//! container and kept by it (so where locks belong to the process, no descriptor of the file is closed before the
//! container's own, ADR-0067), and the container's mapping when it has one. The bytes below a committed `log_end`
//! never change (SPEC §4.7), and a compaction writes a new file and renames it over the path, leaving the old one to
//! the handles that hold it, so every range stays readable for as long as the reader lives.

use std::borrow::Cow;
use std::io;
use std::ops::Range;
use std::sync::{Arc, PoisonError};

use persia_format::frame::{FRAME_HEADER_LEN, Frame, FrameHeader, FrameKind};
use persia_format::source::ByteSource;
use persia_format::{Corruption, Error as FormatError};

use super::{
    Container, ContainerFile, Error, FIRST_FRAME_OFFSET, FrameRef, FrameSource, Result,
    cut_from_outside, read_at, u64_from_usize,
};

/// The payload of one committed frame, read by ranges (see the module docs).
#[derive(Debug)]
pub struct FrameRanges<F> {
    /// A second handle on the file the frame is in.
    file: Arc<F>,
    /// The container's mapping of `12288..log_end` when the frame was located, if it had one.
    window: Option<ByteSource>,
    /// The frame, as its header describes it.
    frame: FrameRef,
    /// The payload's length, as the header gave it and the caller checked.
    payload_len: u64,
}

// By hand: a derive would ask `F: Clone`, and the handle is shared, not cloned.
impl<F> Clone for FrameRanges<F> {
    fn clone(&self) -> Self {
        Self {
            file: Arc::clone(&self.file),
            window: self.window.clone(),
            frame: self.frame,
            payload_len: self.payload_len,
        }
    }
}

impl<F: ContainerFile> Container<F> {
    /// The frame at `offset`, read by ranges (SPEC §8.7.1, ADR-0073): its header is read (from the mapping if it
    /// covers it) and must be a frame of `kind`, `flags` 0, `len` bytes in all and `payload_len` bytes of payload,
    /// ending at or below [`Container::end`]. Nothing else of the frame is read, and its CRC is not checked: the
    /// caller reads the payload's ranges through [`FrameRanges::read`] and checks what it interprets, and
    /// verification reads it whole ([`FrameRanges::read_whole`]).
    ///
    /// The second handle on the file is made at the first call ([`ContainerFile::try_clone_handle`]) and kept by the
    /// container: every reader it hands out shares it.
    ///
    /// ```
    /// use persia_format::block::Compression;
    /// use persia_format::frame::FrameKind;
    /// use persia_storage::container::{Commit, Container, Mode};
    ///
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let mut c = Container::create(&path)?;
    /// let segment = c.append(FrameKind::Segment, b"segment bytes", Compression::None)?;
    /// let manifest = c.append(FrameKind::Manifest, b"manifest", Compression::None)?;
    /// c.commit(Commit { manifest, wal_start: c.end(), fence_token: 0 })?;
    /// drop(c);
    ///
    /// let c = Container::open(&path, Mode::ReadOnly)?;
    /// let ranges = c.frame_ranges(segment.offset, FrameKind::Segment, segment.len, 13)?;
    /// assert_eq!(&*ranges.read(8..13)?, b"bytes");
    /// assert_eq!(ranges.read(8..13)?.base_offset(), segment.offset + 24 + 8);
    /// // The kind, the lengths and the flags must be the ones the caller expects.
    /// assert!(c.frame_ranges(segment.offset, FrameKind::Segment, segment.len, 12).is_err());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`Error::InvalidInput`] if `offset` is outside the frames; [`Error::Format`] (corruption) for a bad magic, a
    /// frame past [`Container::end`], another kind or length ([`Corruption::WrongFrame`]), or `flags` other than 0
    /// ([`Corruption::RangedFrameFlags`]); [`Error::Io`] if the header cannot be read or the file has no second
    /// handle (then [`io::ErrorKind::Unsupported`]: read the frame whole instead).
    pub fn frame_ranges(
        &self,
        offset: u64,
        kind: FrameKind,
        len: u64,
        payload_len: u64,
    ) -> Result<FrameRanges<F>> {
        let header_len = u64_from_usize(FRAME_HEADER_LEN);
        let head_end = offset.checked_add(header_len);
        if offset < FIRST_FRAME_OFFSET || head_end.is_none_or(|e| e > self.end) {
            return Err(Error::InvalidInput(format!(
                "no frame at {offset}: frames are in {FIRST_FRAME_OFFSET}..{}",
                self.end
            )));
        }
        let window = self.mapped.as_ref().and_then(|m| m.window.clone());
        let head_end = offset.saturating_add(header_len);
        let head = match &window {
            Some(w) if head_end <= w.end_offset() && offset >= w.base_offset() => {
                w.slice(offset..head_end)?
            }
            _ => self.read(offset, header_len)?,
        };
        let header = FrameHeader::decode(&mut head.reader())?;
        header.check_fits(self.end)?;
        if header.kind() != kind || header.total_len() != len || header.payload_len() != payload_len
        {
            return Err(FormatError::Corrupt {
                offset,
                reason: Corruption::WrongFrame {
                    expected_kind: kind.to_u8(),
                    expected_len: len,
                    found_kind: header.kind().to_u8(),
                    found_len: header.total_len(),
                },
            }
            .into());
        }
        if header.flags() != 0 {
            return Err(FormatError::Corrupt {
                offset: offset.saturating_add(5),
                reason: Corruption::RangedFrameFlags {
                    kind: kind.to_u8(),
                    flags: header.flags(),
                },
            }
            .into());
        }
        Ok(FrameRanges {
            file: self.ranges_handle()?,
            window,
            frame: FrameRef::of_header(&header),
            payload_len,
        })
    }

    /// Asks for the bytes `offset..offset + len` of the frames to be read ahead of the reads that will want them
    /// (SPEC §10.6, ROADMAP 15.2.49): an open asks for every live segment frame's header and footer before it reads
    /// the first (ADR-0073 amended). A hint: the range is cut to the frames (`12288..end`), a range outside them asks
    /// for nothing, nothing is read and nothing fails. A no-op where the file or the platform gives no hint
    /// ([`ContainerFile::advise_willneed`]).
    ///
    /// ```
    /// use persia_format::block::Compression;
    /// use persia_format::frame::FrameKind;
    /// use persia_storage::container::{Commit, Container, Mode};
    ///
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let mut c = Container::create(&path)?;
    /// let segment = c.append(FrameKind::Segment, b"segment bytes", Compression::None)?;
    /// let manifest = c.append(FrameKind::Manifest, b"manifest", Compression::None)?;
    /// c.commit(Commit { manifest, wal_start: c.end(), fence_token: 0 })?;
    /// c.advise_read(segment.offset, 24);
    /// // The frame reads as it did.
    /// assert_eq!(c.read_frame(segment.offset, 64)?.payload, b"segment bytes");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn advise_read(&self, offset: u64, len: u64) {
        let from = offset.max(FIRST_FRAME_OFFSET);
        let to = offset.saturating_add(len).min(self.end);
        if from < to {
            self.file.advise_willneed(from, to.saturating_sub(from));
        }
    }

    /// The second handle [`FrameRanges`] read through: made once, kept until the container drops.
    ///
    /// Where this handle holds the writer lock and locks belong to the process (`!locks_per_handle`, NFS-style), there
    /// is none: a reader may outlive the container (a snapshot), and closing its descriptor after the container's own
    /// would drop a lock another handle of this process took on the file since (a writer opened again, ADR-0067). The
    /// caller then reads the frame whole ([`io::ErrorKind::Unsupported`]).
    fn ranges_handle(&self) -> Result<Arc<F>> {
        if self.file_locked && !self.file.locks_per_handle() {
            return Err(Error::Io {
                op: "open a second handle",
                source: io::ErrorKind::Unsupported.into(),
            });
        }
        let mut kept = self
            .ranges_handle
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(file) = kept.as_ref() {
            return Ok(Arc::clone(file));
        }
        let file = Arc::new(
            self.file
                .try_clone_handle()
                .map_err(Error::io("open a second handle"))?,
        );
        *kept = Some(Arc::clone(&file));
        Ok(file)
    }
}

impl<F: ContainerFile> FrameRanges<F> {
    /// The frame, as its header describes it (and as the caller's location gave it).
    pub fn frame(&self) -> FrameRef {
        self.frame
    }

    /// The payload's length: what the header says, which the caller checked.
    pub fn payload_len(&self) -> u64 {
        self.payload_len
    }

    fn payload_start(&self) -> u64 {
        self.frame
            .offset
            .saturating_add(u64_from_usize(FRAME_HEADER_LEN))
    }

    /// End of the stored payload, before its padding and the frame's trailer.
    fn payload_end(&self) -> u64 {
        self.payload_start().saturating_add(self.payload_len)
    }

    /// Asks for the payload bytes `range` (relative to the payload's first byte) to be read ahead of the
    /// [`Self::read`]s that will want them (SPEC §10.6, ROADMAP 15.2.49, ADR-0073 amended), through the handle the
    /// ranges are read with; the mapping reads the same page cache. A hint: the part of `range` past the payload is
    /// not asked for, an empty or inverted range asks for nothing, nothing is read and nothing fails. A no-op where
    /// the file or the platform gives no hint ([`ContainerFile::advise_willneed`]).
    ///
    /// ```
    /// use persia_format::block::Compression;
    /// use persia_format::frame::FrameKind;
    /// use persia_storage::container::{Commit, Container, Mode};
    ///
    /// # let dir = tempfile::tempdir()?;
    /// # let path = dir.path().join("app.persia");
    /// let mut c = Container::create(&path)?;
    /// let segment = c.append(FrameKind::Segment, b"segment bytes", Compression::None)?;
    /// let manifest = c.append(FrameKind::Manifest, b"manifest", Compression::None)?;
    /// c.commit(Commit { manifest, wal_start: c.end(), fence_token: 0 })?;
    /// drop(c);
    ///
    /// let c = Container::open(&path, Mode::ReadOnly)?;
    /// let ranges = c.frame_ranges(segment.offset, FrameKind::Segment, segment.len, 13)?;
    /// ranges.advise(8..13);
    /// ranges.advise(8..1 << 40); // cut to the payload
    /// assert_eq!(&*ranges.read(8..13)?, b"bytes");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn advise(&self, range: Range<u64>) {
        let start = self.payload_start();
        let from = start.saturating_add(range.start.min(self.payload_len));
        let to = start.saturating_add(range.end.min(self.payload_len));
        if from < to {
            self.file.advise_willneed(from, to.saturating_sub(from));
        }
    }

    /// The payload bytes `range` (relative to the payload's first byte), at their absolute offset in the file: a slice
    /// of the mapping when it covers them, else read with a positioned read.
    ///
    /// # Errors
    /// [`Error::InvalidInput`] for an inverted range or one past the payload (a caller error: ranges come from the
    /// segment's checked footer and tables); [`Error::Format`] (corruption) if the file ends before the range (it
    /// was cut below a committed `log_end`, which no Persia writer does, SPEC §4.7); [`Error::Io`] otherwise.
    pub fn read(&self, range: Range<u64>) -> Result<ByteSource> {
        let start = self.payload_start();
        let (from, to) = range
            .start
            .checked_add(start)
            .zip(range.end.checked_add(start))
            .filter(|&(from, to)| from <= to && to <= self.payload_end())
            .ok_or_else(|| {
                Error::InvalidInput(format!(
                    "range {}..{} outside the payload of the frame at {}",
                    range.start, range.end, self.frame.offset
                ))
            })?;
        if let Some(w) = &self.window
            && from >= w.base_offset()
            && to <= w.end_offset()
        {
            return Ok(w.slice(from..to)?);
        }
        let len = to.saturating_sub(from);
        let bytes = read_at(&*self.file, from, len)
            .map_err(|e| cut_from_outside(e, &*self.file, from, len))?;
        Ok(ByteSource::with_base_offset(bytes.into(), from))
    }

    /// The whole frame, read and validated (SPEC §4.4: CRC, padding, `reserved`), with its payload: what verification
    /// checks of a frame the open read by ranges (SPEC §8.6, ADR-0073). `max_payload` is the bomb limit, as for
    /// [`Container::read_frame_source`].
    ///
    /// # Errors
    /// [`Error::Format`] if the frame is invalid, is no longer the frame [`Container::frame_ranges`] checked, or its
    /// payload exceeds `max_payload`; [`Error::Io`].
    pub fn read_whole(&self, max_payload: usize) -> Result<FrameSource> {
        let FrameRef { offset, len, .. } = self.frame;
        let end = offset.saturating_add(len);
        let bytes = match &self.window {
            Some(w) if offset >= w.base_offset() && end <= w.end_offset() => {
                w.slice(offset..end)?
            }
            _ => {
                let bytes = read_at(&*self.file, offset, len)
                    .map_err(|e| cut_from_outside(e, &*self.file, offset, len))?;
                ByteSource::with_base_offset(bytes.into(), offset)
            }
        };
        let frame = Frame::decode(&mut bytes.reader())?;
        let found = FrameRef::of(&frame);
        let payload_len = FrameHeader::decode(&mut bytes.reader())?.payload_len();
        if (found.kind, found.len, payload_len)
            != (self.frame.kind, self.frame.len, self.payload_len)
        {
            return Err(FormatError::Corrupt {
                offset,
                reason: Corruption::WrongFrame {
                    expected_kind: self.frame.kind.to_u8(),
                    expected_len: self.frame.len,
                    found_kind: found.kind.to_u8(),
                    found_len: found.len,
                },
            }
            .into());
        }
        let payload = match frame.payload(max_payload)? {
            Cow::Borrowed(stored) => {
                let start = self.payload_start();
                bytes.slice(start..start.saturating_add(u64_from_usize(stored.len())))?
            }
            Cow::Owned(decompressed) => ByteSource::new(decompressed.into()),
        };
        Ok(FrameSource {
            frame: found,
            payload,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

    use std::fs::{File, OpenOptions};
    use std::io::{Seek, SeekFrom, Write};

    use persia_format::block::Compression;
    use persia_format::frame::FrameKind;

    use super::*;
    use crate::container::{Commit, Mode};

    const PAYLOAD: &[u8] = b"0123456789abcdefghij";

    /// A committed container with one Segment frame (`PAYLOAD`, stored with `compression`), and that frame.
    fn fixture(compression: Compression) -> (tempfile::TempDir, std::path::PathBuf, FrameRef) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.persia");
        let mut c = Container::create(&path).unwrap();
        let segment = c.append(FrameKind::Segment, PAYLOAD, compression).unwrap();
        let manifest = c
            .append(FrameKind::Manifest, b"m", Compression::None)
            .unwrap();
        let wal_start = c.end();
        c.commit(Commit {
            manifest,
            wal_start,
            fence_token: 0,
        })
        .unwrap();
        (dir, path, segment)
    }

    fn payload_len() -> u64 {
        u64_from_usize(PAYLOAD.len())
    }

    #[test]
    fn reads_ranges_at_their_offsets_and_outlives_the_container() {
        let (_dir, path, f) = fixture(Compression::None);
        for mode in [Mode::ReadOnly, Mode::ReadWrite] {
            let c = Container::open(&path, mode).unwrap();
            let r = c
                .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
                .unwrap();
            assert_eq!(r.frame(), f);
            assert_eq!(r.payload_len(), payload_len());
            let start = f.offset + 24;
            for (a, b) in [(0, 20), (0, 0), (3, 7), (19, 20), (20, 20)] {
                let got = r.read(a..b).unwrap();
                assert_eq!(
                    &*got,
                    &PAYLOAD[usize::try_from(a).unwrap()..usize::try_from(b).unwrap()]
                );
                assert_eq!(got.base_offset(), start + a);
            }
            // A second reader shares the container's handle; both keep reading after the container is gone.
            let r2 = c
                .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
                .unwrap();
            assert!(Arc::ptr_eq(&r.file, &r2.file));
            drop(c);
            assert_eq!(&*r.read(10..20).unwrap(), b"abcdefghij");
            assert_eq!(&*r2.read_whole(1 << 20).unwrap().payload, PAYLOAD);
        }
    }

    #[test]
    fn a_range_outside_the_payload_is_a_caller_error() {
        let (_dir, path, f) = fixture(Compression::None);
        let c = Container::open(&path, Mode::ReadOnly).unwrap();
        let r = c
            .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
            .unwrap();
        #[allow(clippy::reversed_empty_ranges)]
        for range in [0..21, 21..22, 5..4, u64::MAX - 1..u64::MAX] {
            assert!(
                matches!(r.read(range.clone()), Err(Error::InvalidInput(_))),
                "{range:?}"
            );
        }
    }

    /// A header whose length runs past the container's end is corruption, even when the caller asks for exactly that
    /// length: the frame must end at or below `end` (SPEC §4.4 rule 2, §8.7.1).
    #[test]
    fn a_header_running_past_the_end_is_corrupt() {
        let (_dir, path, f) = fixture(Compression::None);
        let huge = 1_u64 << 40;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        file.seek(SeekFrom::Start(f.offset + 8)).unwrap();
        file.write_all(&huge.to_le_bytes()).unwrap();
        drop(file);
        let c = Container::open(&path, Mode::ReadOnly).unwrap();
        let total = 24 + huge + 8;
        let e = c
            .frame_ranges(f.offset, FrameKind::Segment, total, huge)
            .unwrap_err();
        assert!(e.is_corruption(), "{e:?}");
    }

    #[test]
    fn the_header_must_be_the_one_the_location_names() {
        let (_dir, path, f) = fixture(Compression::None);
        let c = Container::open(&path, Mode::ReadOnly).unwrap();
        let corrupt = |r: Result<FrameRanges<File>>| {
            let e = r.unwrap_err();
            assert!(e.is_corruption(), "{e:?}");
            e
        };
        let wrong = |e: Error| {
            matches!(
                e,
                Error::Format(FormatError::Corrupt {
                    reason: Corruption::WrongFrame { .. },
                    ..
                })
            )
        };
        assert!(wrong(corrupt(c.frame_ranges(
            f.offset,
            FrameKind::TombstoneSidecar,
            f.len,
            payload_len()
        ))));
        assert!(wrong(corrupt(c.frame_ranges(
            f.offset,
            FrameKind::Segment,
            f.len + 8,
            payload_len()
        ))));
        assert!(wrong(corrupt(c.frame_ranges(
            f.offset,
            FrameKind::Segment,
            f.len,
            payload_len() - 1
        ))));
        // Not a frame start: the magic is not there.
        let e = corrupt(c.frame_ranges(f.offset + 8, FrameKind::Segment, f.len, payload_len()));
        assert!(
            matches!(
                e,
                Error::Format(FormatError::Corrupt {
                    reason: Corruption::BadFrameMagic,
                    ..
                })
            ),
            "{e:?}"
        );
        assert!(matches!(
            c.frame_ranges(8, FrameKind::Segment, f.len, payload_len()),
            Err(Error::InvalidInput(_))
        ));
        assert!(matches!(
            c.frame_ranges(c.end(), FrameKind::Segment, f.len, payload_len()),
            Err(Error::InvalidInput(_))
        ));
    }

    #[test]
    fn a_frame_with_flags_is_corrupt_when_read_by_ranges() {
        // A payload zstd shrinks, so the frame is stored compressed (flags bit0).
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("z.persia");
        let mut c = Container::create(&path).unwrap();
        let f = c
            .append(
                FrameKind::Segment,
                &[b'a'; 4096],
                Compression::Zstd { level: 3 },
            )
            .unwrap();
        assert!(f.len < 4096, "stored compressed");
        let manifest = c
            .append(FrameKind::Manifest, b"m", Compression::None)
            .unwrap();
        let wal_start = c.end();
        c.commit(Commit {
            manifest,
            wal_start,
            fence_token: 0,
        })
        .unwrap();
        drop(c);
        let c = Container::open(&path, Mode::ReadOnly).unwrap();
        // Its stored length is the compressed one; ask for whatever the header says, so only the flags differ.
        let stored = f.len - 32;
        let mut payload_len = None;
        for len in stored.saturating_sub(7)..=stored {
            if let Err(Error::Format(FormatError::Corrupt {
                reason: Corruption::RangedFrameFlags { kind, flags },
                ..
            })) = c.frame_ranges(f.offset, FrameKind::Segment, f.len, len)
            {
                assert_eq!((kind, flags), (FrameKind::Segment.to_u8(), 1));
                payload_len = Some(len);
            }
        }
        assert!(
            payload_len.is_some(),
            "no payload length gave RangedFrameFlags"
        );
    }

    /// Damage only the frame CRC covers is not seen by a range read and is by `read_whole`; damage inside the payload
    /// reads back as it is (the segment's inner checksums are the reader's to check).
    #[test]
    fn read_whole_finds_what_ranges_do_not_check() {
        let (_dir, path, f) = fixture(Compression::None);
        // The padding after the 20-byte payload (4 bytes), then a payload byte.
        for (at, what) in [
            (f.offset + 24 + 20, "padding"),
            (f.offset + 24 + 3, "payload"),
        ] {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            file.seek(SeekFrom::Start(at)).unwrap();
            file.write_all(&[0x5a]).unwrap();
            drop(file);
            let c = Container::open(&path, Mode::ReadOnly).unwrap();
            let r = c
                .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
                .unwrap();
            assert_eq!(r.read(0..20).unwrap().len(), 20, "{what}");
            let e = r.read_whole(1 << 20).unwrap_err();
            assert!(e.is_corruption(), "{what}: {e:?}");
        }
    }

    /// A file cut below a range the reader was handed (no Persia writer does that, SPEC §4.7) reads as corruption.
    #[test]
    fn a_file_cut_below_a_range_is_corrupt() {
        let (_dir, path, f) = fixture(Compression::None);
        let c = Container::open(&path, Mode::ReadOnly).unwrap();
        let r = c
            .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
            .unwrap();
        drop(c);
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(f.offset + 24 + 10)
            .unwrap();
        let e = r.read_whole(1 << 20).unwrap_err();
        assert!(e.is_corruption(), "{e:?}");
        let e = r.read(5..20).unwrap_err();
        assert!(e.is_corruption(), "{e:?}");
        assert_eq!(&*r.read(0..10).unwrap(), b"0123456789");
    }

    /// The same for a frame read whole (ROADMAP 13.0.33): a cut frame that was committed is corruption, for a reader
    /// and a writer. Past the committed `log_end` a reader holds nothing: a writer's recovery may truncate there, so a
    /// short read stays an I/O error, while a writer knows that nobody else may.
    #[test]
    fn a_cut_frame_read_whole_is_corrupt_unless_a_writer_may_have_truncated_it() {
        for mode in [Mode::ReadOnly, Mode::ReadWrite] {
            let (_dir, path, f) = fixture(Compression::None);
            let mut c = Container::open(&path, Mode::ReadWrite).unwrap();
            let logged = c
                .append(FrameKind::WalChunk, b"logged", Compression::None)
                .unwrap();
            c.sync().unwrap();
            if mode == Mode::ReadOnly {
                drop(c);
                c = Container::open(&path, Mode::ReadOnly).unwrap();
            }
            assert_eq!(c.read_frame(logged.offset, 100).unwrap().payload, b"logged");
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            for (offset, corrupt) in [(logged.offset, mode == Mode::ReadWrite), (f.offset, true)] {
                // Its header stays, then nothing does.
                for left in [25, 0] {
                    file.set_len(offset + left).unwrap();
                    for e in [
                        c.read_frame(offset, 100).unwrap_err(),
                        c.read_frame_source(offset, 100).unwrap_err(),
                    ] {
                        assert_eq!(e.is_corruption(), corrupt, "{mode:?}, {left} left: {e:?}");
                    }
                }
            }
        }
    }

    /// A committed container on a simulated file that records what it is asked to read ahead, with one Segment frame.
    fn recording() -> (Container<crate::container::sim::SimFile>, FrameRef) {
        let mut c = Container::create_on(crate::container::sim::SimFile::new(), [7; 16]).unwrap();
        let segment = c
            .append(FrameKind::Segment, PAYLOAD, Compression::None)
            .unwrap();
        let manifest = c
            .append(FrameKind::Manifest, b"m", Compression::None)
            .unwrap();
        let wal_start = c.end();
        c.commit(Commit {
            manifest,
            wal_start,
            fence_token: 0,
        })
        .unwrap();
        c.file().record_advice();
        (c, segment)
    }

    /// ROADMAP 15.2.49: a hint names the payload range at its offset in the file, cut to the payload; an empty, an
    /// inverted or an outside range asks for nothing; and the hint reads nothing and fails nothing.
    #[test]
    fn advise_asks_for_the_payload_range_at_its_file_offset() {
        let (c, f) = recording();
        let r = c
            .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
            .unwrap();
        let start = f.offset + 24;
        r.advise(0..20);
        r.advise(3..7);
        r.advise(15..1 << 40);
        r.advise(u64::MAX - 1..u64::MAX);
        r.advise(20..25);
        r.advise(5..5);
        #[allow(clippy::reversed_empty_ranges)]
        r.advise(7..3);
        assert_eq!(
            c.file().take_advised(),
            [(start, 20), (start + 3, 4), (start + 15, 5)]
        );
        // Taken: the record starts again, and a read asks for nothing.
        assert_eq!(&*r.read(3..7).unwrap(), b"3456");
        assert_eq!(c.file().take_advised(), []);
        // The reader outlives the container, and so does its hint (the handle is shared).
        let file = c.file().clone();
        drop(c);
        r.advise(1..2);
        assert_eq!(file.take_advised(), [(start + 1, 1)]);
    }

    /// ROADMAP 15.2.49: the container's own hint is cut to the frames, `12288..end`.
    #[test]
    fn advise_read_is_cut_to_the_frames() {
        let (c, f) = recording();
        let end = c.end();
        c.advise_read(f.offset, 24);
        c.advise_read(0, FIRST_FRAME_OFFSET + 10);
        c.advise_read(end - 4, 100);
        c.advise_read(0, 100);
        c.advise_read(end, 100);
        c.advise_read(u64::MAX, 100);
        c.advise_read(f.offset, 0);
        assert_eq!(
            c.file().take_advised(),
            [(f.offset, 24), (FIRST_FRAME_OFFSET, 10), (end - 4, 4)]
        );
    }

    /// ROADMAP 15.2.49: a file that does not record keeps nothing, and a hint on a real file changes no read.
    #[test]
    fn a_hint_changes_no_read() {
        let (c, f) = recording();
        assert_eq!(crate::container::sim::SimFile::new().take_advised(), []);
        let plain = crate::container::sim::SimFile::new();
        ContainerFile::advise_willneed(&plain, 0, 10);
        assert_eq!(plain.take_advised(), []);
        drop((c, f));
        let (_dir, path, f) = fixture(Compression::None);
        for mode in [Mode::ReadOnly, Mode::ReadWrite] {
            let c = Container::open(&path, mode).unwrap();
            c.advise_read(f.offset, f.len);
            let r = c
                .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
                .unwrap();
            r.advise(0..20);
            assert_eq!(&*r.read(0..20).unwrap(), PAYLOAD);
            assert_eq!(&*r.read_whole(1 << 20).unwrap().payload, PAYLOAD);
        }
    }

    /// ROADMAP 15.2.49: a hint whose end no `u64` holds is cut to the payload or to the frames, never wrapped around:
    /// `offset + len` saturates, so such a range asks for what is there from its start on, and nothing when it
    /// starts at or past the end.
    #[test]
    fn a_hint_whose_end_overflows_is_cut_not_wrapped() {
        let (c, f) = recording();
        let r = c
            .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
            .unwrap();
        let start = f.offset + 24;
        r.advise(0..u64::MAX);
        r.advise(19..u64::MAX);
        r.advise(20..u64::MAX);
        r.advise(21..u64::MAX);
        r.advise(u64::MAX..u64::MAX);
        r.advise(u64::MAX - 3..u64::MAX);
        r.advise(0..0);
        assert_eq!(c.file().take_advised(), [(start, 20), (start + 19, 1)]);

        let end = c.end();
        let frames = end - FIRST_FRAME_OFFSET;
        c.advise_read(0, u64::MAX);
        c.advise_read(FIRST_FRAME_OFFSET, u64::MAX);
        c.advise_read(f.offset + 1, u64::MAX);
        c.advise_read(end - 1, u64::MAX);
        c.advise_read(end - 1, 1);
        c.advise_read(end, u64::MAX);
        c.advise_read(u64::MAX - 1, u64::MAX);
        c.advise_read(u64::MAX, u64::MAX);
        c.advise_read(u64::MAX, 0);
        // The superblock slots are not frames: a range that ends at the first frame asks for nothing.
        c.advise_read(0, FIRST_FRAME_OFFSET);
        c.advise_read(FIRST_FRAME_OFFSET - 1, 1);
        c.advise_read(FIRST_FRAME_OFFSET - 1, 2);
        assert_eq!(
            c.file().take_advised(),
            [
                (FIRST_FRAME_OFFSET, frames),
                (FIRST_FRAME_OFFSET, frames),
                (f.offset + 1, end - f.offset - 1),
                (end - 1, 1),
                (end - 1, 1),
                (FIRST_FRAME_OFFSET, 1),
            ]
        );
    }

    /// ROADMAP 15.2.49: the frame at the very end of the file. A hint for its payload stops at the payload's last
    /// byte (the padding and the trailer after it are not the payload's), and the container's own hint at the last
    /// byte of the file: nothing past the end is ever asked for.
    #[test]
    fn a_hint_for_the_last_frame_of_the_file_stops_where_it_ends() {
        let (mut c, _) = recording();
        // 13 bytes: the frame is padded to its alignment after them.
        let last = c
            .append(FrameKind::Segment, b"the last one!", Compression::None)
            .unwrap();
        c.sync().unwrap();
        let end = c.end();
        assert_eq!(last.offset + last.len, end);
        assert_eq!(
            c.file().file_len().unwrap(),
            end,
            "the last frame ends the file"
        );
        let r = c
            .frame_ranges(last.offset, FrameKind::Segment, last.len, 13)
            .unwrap();
        let start = last.offset + 24;
        assert!(start + 13 < end, "the frame has a tail after its payload");
        c.file().take_advised();
        r.advise(0..13);
        r.advise(0..14);
        r.advise(12..u64::MAX);
        r.advise(13..14);
        r.advise(5..9);
        c.advise_read(last.offset, last.len);
        c.advise_read(last.offset, last.len + 1);
        c.advise_read(end - 4, 4);
        c.advise_read(end - 4, 5);
        let asked = c.file().take_advised();
        assert_eq!(
            asked,
            [
                (start, 13),
                (start, 13),
                (start + 12, 1),
                (start + 5, 4),
                (last.offset, last.len),
                (last.offset, last.len),
                (end - 4, 4),
                (end - 4, 4),
            ]
        );
        assert!(asked.iter().all(|(offset, len)| offset + len <= end));
        assert_eq!(&*r.read(0..13).unwrap(), b"the last one!");
    }

    /// ROADMAP 15.2.49: a container whose file goes on after its last valid frame (a torn append). A handle that
    /// opens it asks within its frames, `12288..end`, whatever the file's length: the torn bytes are no frame of
    /// it. Read-only (the tail stays) and read-write (the open truncates it) alike.
    #[test]
    fn hints_are_cut_to_the_frames_of_a_container_with_a_torn_tail() {
        let (mut c, f) = recording();
        let file = c.file().clone();
        let end = c.end();
        // An append whose first 100 bytes alone reached the file: a frame header and part of a payload.
        let torn = c
            .append(FrameKind::Segment, &[7; 300], Compression::None)
            .unwrap();
        c.sync().unwrap();
        assert_eq!(torn.offset, end);
        drop(c);
        file.set_len(end + 100).unwrap();
        file.sync_data().unwrap();
        for mode in [Mode::ReadOnly, Mode::ReadWrite] {
            let c = Container::open_on(file.clone(), mode).unwrap();
            assert_eq!(c.end(), end, "{mode:?}: the torn bytes are no frame");
            if mode == Mode::ReadOnly {
                assert_eq!(
                    file.file_len().unwrap(),
                    end + 100,
                    "a reader leaves the tail"
                );
            }
            let r = c
                .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
                .unwrap();
            file.take_advised();
            c.advise_read(end - 4, 1_000);
            c.advise_read(end, 50);
            c.advise_read(end + 10, 50);
            c.advise_read(0, u64::MAX);
            r.advise(0..u64::MAX);
            let asked = file.take_advised();
            assert_eq!(
                asked,
                [
                    (end - 4, 4),
                    (FIRST_FRAME_OFFSET, end - FIRST_FRAME_OFFSET),
                    (f.offset + 24, 20),
                ],
                "{mode:?}"
            );
            assert_eq!(&*r.read(0..20).unwrap(), PAYLOAD, "{mode:?}");
        }
    }

    /// ROADMAP 15.2.49: a hint is given through the second handle the ranges are read with, made at the first
    /// reader: a container that never handed a reader out has none, and its own hint goes through its own handle.
    /// Hints of several readers of one container, and of the container, arrive in call order on the one file.
    #[test]
    fn hints_of_readers_and_container_arrive_in_call_order() {
        let (mut c, f) = recording();
        let other = c
            .append(FrameKind::Segment, b"another frame", Compression::None)
            .unwrap();
        c.sync().unwrap();
        c.file().take_advised();
        c.advise_read(f.offset, 24);
        let a = c
            .frame_ranges(f.offset, FrameKind::Segment, f.len, payload_len())
            .unwrap();
        let b = c
            .frame_ranges(other.offset, FrameKind::Segment, other.len, 13)
            .unwrap();
        let a_again = a.clone();
        b.advise(0..13);
        a.advise(2..4);
        c.advise_read(other.offset, 24);
        a_again.advise(4..6);
        assert_eq!(
            c.file().take_advised(),
            [
                (f.offset, 24),
                (other.offset + 24, 13),
                (f.offset + 24 + 2, 2),
                (other.offset, 24),
                (f.offset + 24 + 4, 2),
            ]
        );
        // Making a reader, and reading through it, asks for nothing.
        assert_eq!(&*b.read(0..7).unwrap(), b"another");
        assert_eq!(c.file().take_advised(), []);
    }
}
