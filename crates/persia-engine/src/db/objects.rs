//! The container's logical objects behind the [`Storage`] trait (SPEC §3 principle 2, §10.1, ROADMAP 6.3.6).
//!
//! A container stores frames, not names: what a frame is follows from the committed manifest, which locates every
//! segment and tombstone sidecar, and from the superblock, which locates the manifest and the WAL. The view names
//! them with the keys of the remote layout (SPEC §10.4), so code that reads objects reads them the same way from a
//! container and from an object store:
//!
//! | Key | Object |
//! |---|---|
//! | `manifests/<seq:020>.mf` | the committed Manifest frame |
//! | `segments/<collection>/<segment_id>.seg` | a live segment's frame |
//! | `tombstones/<collection>/<segment_id>.<version>.tomb` | a live segment's current sidecar frame |
//! | `wal/<frame_seq:020>.wal` | a `WalChunk` frame from the committed `wal_start` on |
//!
//! The view is read-only. Writes go through the commit protocol (SPEC §4.5), which appends frames and then writes a
//! superblock slot: a frame has no name to `put`, and a commit is not a `put_if_absent` of one object. `put`,
//! `put_if_absent` and `delete` are [`Error::Unsupported`], and [`Storage::capabilities`] claims nothing.
//!
//! Reads fetch and check the whole frame, also for a range of it, and `list` reads the frames of the manifest, the
//! sidecars and the WAL chunks to report their payload lengths: the view serves opens and tools, not hot paths.
//!
//! Every read checks the frame against what the manifest says it is (SPEC §8.7.1, ROADMAP 6.3.7): a frame of the
//! right kind and length, entirely below the committed `log_end`. Anything else is [`Error::Corrupt`].

use std::collections::BTreeMap;
use std::io;
use std::ops::{Deref, Range};
use std::sync::Arc;

use bytes::Bytes;
use persia_format::frame::FrameKind;
use persia_format::source::ByteSource;
use persia_format::{Corruption, Error as FormatError};
use persia_storage::container::{self, Container, ContainerFile, FrameRanges, FrameRef};
use persia_storage::{
    Capabilities, Error, Key, KeyPrefix, ObjectMeta, Op, PutOutcome, Result, Storage,
};

use crate::manifest::{Location, MAX_MANIFEST_LEN, Manifest, SegmentEntry, SegmentId};
use crate::segment::{ReadError, SegmentRanges};
use crate::tombstone::MAX_SIDECAR_LEN;
use crate::wal::MAX_CHUNK_LEN;

/// What a key names.
#[derive(Debug, Clone, Copy)]
enum Target {
    Manifest { offset: u64, len: u64 },
    Segment(SegmentEntry),
    Tombstones { offset: u64, len: u64 },
    Wal(FrameRef),
}

/// A read-only [`Storage`] over the committed objects of a container (see the module docs).
///
/// ```
/// use persia_engine::db::ContainerObjects;
/// use persia_engine::manifest::Manifest;
/// use persia_format::block::Compression;
/// use persia_format::frame::FrameKind;
/// use persia_storage::container::sim::SimFile;
/// use persia_storage::container::{Commit, Container};
/// use persia_storage::{Key, KeyPrefix, Storage};
///
/// let mut c = Container::create_on(SimFile::new(), [1; 16])?;
/// let manifest = Manifest::empty().apply(&Default::default())?;
/// let frame = c.append(FrameKind::Manifest, &manifest.encode()?, Compression::None)?;
/// c.commit(Commit { manifest: frame, wal_start: c.end(), fence_token: 0 })?;
///
/// let objects = ContainerObjects::new(&c, &manifest);
/// let key = Key::new("manifests/00000000000000000001.mf")?;
/// assert_eq!(objects.list(&KeyPrefix::new("")?)?.len(), 1);
/// assert_eq!(Manifest::decode(&objects.get(&key)?)?, manifest);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct ContainerObjects<'a, F> {
    container: Held<'a, F>,
    objects: BTreeMap<String, Target>,
}

/// The container a [`ContainerObjects`] reads: borrowed, or shared with a read-only database's state (ROADMAP 6.6.6).
#[derive(Debug)]
enum Held<'a, F> {
    Borrowed(&'a Container<F>),
    Shared(Arc<Container<F>>),
}

impl<F> Deref for Held<'_, F> {
    type Target = Container<F>;

    fn deref(&self) -> &Container<F> {
        match self {
            Self::Borrowed(c) => c,
            Self::Shared(c) => c,
        }
    }
}

/// The key of a segment (SPEC §10.4).
pub(crate) fn segment_key(collection: &str, entry: &SegmentEntry) -> String {
    format!("segments/{collection}/{}.seg", entry.id)
}

/// The key of version `version` of a segment's tombstone sidecar (SPEC §10.4).
pub(crate) fn sidecar_key(collection: &str, id: SegmentId, version: u64) -> String {
    format!("tombstones/{collection}/{id}.{version}.tomb")
}

impl<'a, F: ContainerFile> ContainerObjects<'a, F> {
    /// The objects of `container` as `manifest` describes them. `manifest` must be the one the container's
    /// superblock commits ([`super::Database::objects`] passes it): another one gives a view whose keys disagree with
    /// the frames. With no commit yet (`seq` 0) there is no manifest object.
    pub fn new(container: &'a Container<F>, manifest: &Manifest) -> Self {
        Self::of(Held::Borrowed(container), manifest)
    }

    /// [`ContainerObjects::new`] holding `container`, so the view outlives the borrow it was made from: what
    /// [`super::ReadOnlyDatabase::objects`] returns, since a refresh may replace the database's container meanwhile
    /// (ROADMAP 6.6.6).
    pub fn shared(container: Arc<Container<F>>, manifest: &Manifest) -> ContainerObjects<'static, F>
    where
        F: 'static,
    {
        ContainerObjects::of(Held::Shared(container), manifest)
    }

    fn of(container: Held<'a, F>, manifest: &Manifest) -> Self {
        let sb = container.superblock();
        let mut objects = BTreeMap::new();
        if sb.seq != 0 {
            let manifest = Target::Manifest {
                offset: sb.manifest_off,
                len: sb.manifest_len,
            };
            objects.insert(format!("manifests/{:020}.mf", sb.seq), manifest);
        }
        for collection in manifest.collections() {
            let name = collection.name();
            for entry in collection.segments() {
                objects.insert(segment_key(name, entry), Target::Segment(*entry));
                if let Some(t) = entry.tombstones {
                    // An object location here is caught by `Manifest::check_layout`; the view then has no sidecar.
                    if let Location::Frame { offset, len } = t.location {
                        let key = sidecar_key(name, entry.id, t.version);
                        objects.insert(key, Target::Tombstones { offset, len });
                    }
                }
            }
        }
        for frame in container.frames() {
            if frame.kind == FrameKind::WalChunk && frame.end() <= sb.log_end {
                objects.insert(
                    format!("wal/{:020}.wal", frame.frame_seq),
                    Target::Wal(*frame),
                );
            }
        }
        Self { container, objects }
    }

    fn target(&self, key: &Key) -> Result<Target> {
        self.objects
            .get(key.as_str())
            .copied()
            .ok_or_else(|| Error::NotFound { key: key.clone() })
    }

    /// The payload of the object `key` names, after checking its frame.
    fn payload(&self, key: &Key, op: Op) -> Result<ByteSource> {
        let (kind, offset, len, max) = match self.target(key)? {
            Target::Manifest { offset, len } => {
                (FrameKind::Manifest, offset, len, MAX_MANIFEST_LEN)
            }
            Target::Segment(entry) => {
                let Location::Frame { offset, len } = entry.location else {
                    return Err(wrong_frame(key, FrameKind::Segment, 0, 0, None));
                };
                // A payload longer than `usize` cannot be read anyway; the frame check below reports it.
                let max = usize::try_from(entry.size).unwrap_or(usize::MAX);
                (FrameKind::Segment, offset, len, max)
            }
            Target::Tombstones { offset, len } => {
                (FrameKind::TombstoneSidecar, offset, len, MAX_SIDECAR_LEN)
            }
            Target::Wal(frame) => (FrameKind::WalChunk, frame.offset, frame.len, MAX_CHUNK_LEN),
        };
        let log_end = self.container.superblock().log_end;
        if offset.checked_add(len).is_none_or(|end| end > log_end) {
            return Err(wrong_frame(key, kind, offset, len, None));
        }
        let read = self
            .container
            .read_frame_source(offset, max)
            .map_err(|e| container_error(key, op, e))?;
        if read.frame.kind != kind || read.frame.len != len {
            return Err(wrong_frame(key, kind, offset, len, Some(read.frame)));
        }
        if let Target::Segment(entry) = self.target(key)?
            && u64::try_from(read.payload.len()).ok() != Some(entry.size)
        {
            return Err(Error::ShortRead {
                key: key.clone(),
                requested: 0..entry.size,
                returned: u64::try_from(read.payload.len()).unwrap_or(u64::MAX),
            });
        }
        Ok(read.payload)
    }
}

/// Where an open reads the objects a manifest names (ROADMAP 12.3.7): a container's frames, or an object store.
pub(crate) trait CommittedObjects {
    /// The segment of `entry`, stored under `key`, to read by ranges; `None` when it can only be read whole.
    fn open_ranges(
        &self,
        key: &Key,
        entry: &SegmentEntry,
    ) -> Result<Option<Arc<dyn SegmentRanges>>>;

    /// The whole segment of `entry`, stored under `key`.
    fn read_segment(&self, key: &Key, entry: &SegmentEntry) -> Result<ByteSource>;

    /// The whole tombstone sidecar stored under `key`.
    fn read_sidecar(&self, key: &Key) -> Result<Bytes>;
}

impl<F: ContainerFile + Sync + 'static> CommittedObjects for ContainerObjects<'_, F> {
    fn open_ranges(&self, key: &Key, _: &SegmentEntry) -> Result<Option<Arc<dyn SegmentRanges>>> {
        self.segment_ranges(key)
    }

    fn read_segment(&self, key: &Key, entry: &SegmentEntry) -> Result<ByteSource> {
        self.get_range(key, 0..entry.size)
    }

    fn read_sidecar(&self, key: &Key) -> Result<Bytes> {
        self.get(key)
    }
}

impl<F: ContainerFile + 'static> ContainerObjects<'_, F> {
    /// The segment `key` names, to read by ranges (SPEC §8.7.1, ROADMAP 15.2.43, ADR-0073): its frame must lie below
    /// the committed `log_end`, and its header must be a `Segment` frame with `flags` 0, of the location's length and
    /// the entry's payload length. Nothing else is read and the frame CRC is not checked: the segment checks what it
    /// reads ([`Segment::open_ranged`](crate::segment::Segment::open_ranged)), and verification the whole frame.
    ///
    /// `Ok(None)` when the container's file has no second handle to read through
    /// ([`ContainerFile::try_clone_handle`] reports `Unsupported`): read it whole with [`Storage::get_range`].
    ///
    /// # Errors
    /// [`Error::NotFound`] for a key that names no segment; [`Error::Corrupt`] for a location past `log_end` or a frame
    /// header other than the one the location and entry name; [`Error::Io`] if the header cannot be read.
    pub fn segment_ranges(&self, key: &Key) -> Result<Option<Arc<dyn SegmentRanges>>> {
        let Target::Segment(entry) = self.target(key)? else {
            return Err(Error::NotFound { key: key.clone() });
        };
        let Location::Frame { offset, len } = entry.location else {
            return Err(wrong_frame(key, FrameKind::Segment, 0, 0, None));
        };
        let log_end = self.container.superblock().log_end;
        if offset.checked_add(len).is_none_or(|end| end > log_end) {
            return Err(wrong_frame(key, FrameKind::Segment, offset, len, None));
        }
        match self
            .container
            .frame_ranges(offset, FrameKind::Segment, len, entry.size)
        {
            Ok(ranges) => Ok(Some(Arc::new(FrameSegment {
                ranges,
                max_payload: usize::try_from(entry.size).unwrap_or(usize::MAX),
            }))),
            Err(container::Error::Io { source, .. })
                if source.kind() == io::ErrorKind::Unsupported =>
            {
                Ok(None)
            }
            Err(e) => Err(container_error(key, Op::GetRange, e)),
        }
    }
}

/// A committed segment frame read by ranges: the [`SegmentRanges`] a database opens its segments through (ADR-0073).
#[derive(Debug)]
struct FrameSegment<F> {
    ranges: FrameRanges<F>,
    /// The payload's length, the bomb limit of [`FrameRanges::read_whole`].
    max_payload: usize,
}

impl<F: ContainerFile> SegmentRanges for FrameSegment<F> {
    fn len(&self) -> u64 {
        self.ranges.payload_len()
    }

    fn base_offset(&self) -> u64 {
        self.ranges
            .frame()
            .offset
            .saturating_add(u64::try_from(persia_format::frame::FRAME_HEADER_LEN).unwrap_or(0))
    }

    fn read(&self, range: Range<u64>) -> std::result::Result<ByteSource, ReadError> {
        let (offset, len) = (
            self.base_offset().saturating_add(range.start),
            range.end.saturating_sub(range.start),
        );
        self.ranges
            .read(range)
            .map_err(|e| read_error(offset, len, e))
    }

    fn advise(&self, range: Range<u64>) {
        self.ranges.advise(range);
    }

    fn read_whole(&self) -> std::result::Result<ByteSource, ReadError> {
        let frame = self.ranges.frame();
        self.ranges
            .read_whole(self.max_payload)
            .map(|read| read.payload)
            .map_err(|e| read_error(frame.offset, frame.len, e))
    }
}

/// A container error while a segment reads `len` bytes at `offset`: a format error as it is (a corruption, or memory),
/// anything else a [`ReadError::Io`], which is not about the bytes.
fn read_error(offset: u64, len: u64, e: container::Error) -> ReadError {
    match e {
        container::Error::Format(e) => ReadError::Format(e),
        container::Error::Io { source, .. } => ReadError::Io {
            offset,
            len,
            kind: source.kind(),
            message: source.to_string(),
        },
        container::Error::OutOfMemory { bytes } => {
            ReadError::Format(persia_format::Error::OutOfMemory { bytes: Some(bytes) })
        }
        // A range outside the frame: the segment asked for what its checked footer and tables do not name (a bug).
        container::Error::InvalidInput(message) => ReadError::Io {
            offset,
            len,
            kind: io::ErrorKind::InvalidInput,
            message,
        },
        other => ReadError::Io {
            offset,
            len,
            kind: io::ErrorKind::Other,
            message: crate::causes::Causes(&other).to_string(),
        },
    }
}

/// [`Corruption::WrongFrame`] for a location that names `found` (or no frame below `log_end`) instead of a frame of
/// `kind` and `len` bytes.
fn wrong_frame(
    key: &Key,
    kind: FrameKind,
    offset: u64,
    len: u64,
    found: Option<FrameRef>,
) -> Error {
    Error::Corrupt {
        key: key.clone(),
        source: FormatError::Corrupt {
            offset,
            reason: Corruption::WrongFrame {
                expected_kind: kind.to_u8(),
                expected_len: len,
                found_kind: found.map_or(0, |f| f.kind.to_u8()),
                found_len: found.map_or(0, |f| f.len),
            },
        },
    }
}

fn container_error(key: &Key, op: Op, e: container::Error) -> Error {
    match e {
        container::Error::Format(source) => Error::Corrupt {
            key: key.clone(),
            source,
        },
        container::Error::Io { source, .. } => Error::Io {
            op,
            target: key.as_str().to_owned(),
            source,
        },
        other => Error::Io {
            op,
            target: key.as_str().to_owned(),
            source: io::Error::other(crate::causes::Causes(&other).to_string()),
        },
    }
}

/// A write to the view of a container (SPEC §10.1): refused, since a commit is no `put` of one object.
fn read_only(op: Op) -> Error {
    Error::Unsupported {
        op,
        reason: READ_ONLY.into(),
    }
}

/// Why the view of a container refuses a write.
const READ_ONLY: &str = "a container's objects are read-only: a commit writes them";

impl<F: ContainerFile + Sync> Storage for ContainerObjects<'_, F> {
    fn get_range(&self, key: &Key, range: Range<u64>) -> Result<ByteSource> {
        persia_storage::check_range(key, &range)?;
        let payload = self.payload(key, Op::GetRange)?;
        let len = u64::try_from(payload.len()).unwrap_or(u64::MAX);
        if range.end > len {
            return Err(Error::ShortRead {
                key: key.clone(),
                requested: range.clone(),
                returned: len.saturating_sub(range.start),
            });
        }
        let base = payload.base_offset();
        // Both ends are within the payload: checked above.
        let slice = payload
            .slice(base.saturating_add(range.start)..base.saturating_add(range.end))
            .map_err(|source| Error::Corrupt {
                key: key.clone(),
                source,
            })?;
        persia_storage::range_source(key, range, slice.into_bytes())
    }

    fn get(&self, key: &Key) -> Result<Bytes> {
        Ok(self.payload(key, Op::Get)?.into_bytes())
    }

    fn put(&self, _: &Key, _: Bytes) -> Result<()> {
        Err(read_only(Op::Put))
    }

    fn put_if_absent(&self, _: &Key, _: Bytes) -> Result<PutOutcome> {
        Err(read_only(Op::PutIfAbsent))
    }

    fn list(&self, prefix: &KeyPrefix) -> Result<Vec<ObjectMeta>> {
        let mut out = Vec::new();
        for (name, target) in self
            .objects
            .range(prefix.as_str().to_owned()..)
            .take_while(|(name, _)| name.starts_with(prefix.as_str()))
        {
            let key = Key::new(name.as_str())?;
            let size = match target {
                Target::Segment(entry) => entry.size,
                // The payload length is in the frame header; reading the frame also checks it.
                _ => u64::try_from(self.payload(&key, Op::List)?.len()).unwrap_or(u64::MAX),
            };
            // Frames of one file have no times of their own (ADR-0050 item 6).
            out.push(ObjectMeta {
                key,
                size,
                last_modified: None,
            });
        }
        Ok(out)
    }

    fn delete(&self, _: &Key) -> Result<()> {
        Err(read_only(Op::Delete))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    fn unsupported_reason(&self, _: Op) -> std::borrow::Cow<'static, str> {
        READ_ONLY.into()
    }
}
