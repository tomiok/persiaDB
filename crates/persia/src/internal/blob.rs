//! `put_blob`, `get_blob` and `get_blob_range` over a [`BlobStore`] (SPEC §9.2, §9.5, §9.6; ADR-0034, ADR-0051).
//!
//! [`Blobs`] is the writer's handle on its blob store: the store, the pin set GC honors (SPEC §9.5) and the source of
//! upload ids. [`Blobs::put_blob`] reads a blob, stages its chunks under a fresh upload id, and binds it once its id
//! is known and checked; what it returns is durable (the store's `bind` answered, SPEC §18.9 as decided for
//! ROADMAP 9.2.2) and pinned until the caller drops the returned [`Pins`].

use core::ops::Range;
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use persia_blob::{
    BindOutcome, BlobId, BlobManifest, BlobRef, BlobStore, Chunk, ChunkSize, Error, Result,
    ResumeToken, SMALL_BLOB_MAX, UploadId, blob_id_of, read_manifest_range_into, read_range,
};
use persia_engine::db::SegmentIds;

use super::pins::{PinSet, Pinned, Pins};
use super::retry::{RetryClock, SystemRetryClock, backoff};

// The resumed upload of `put_blob` (SPEC §9.4, ROADMAP 9.3.4, 9.3.6, ADR-0053).
mod resume;

/// The MIME type of a blob whose caller names none.
pub const DEFAULT_MIME: &str = "application/octet-stream";

/// The bytes of chunks `put_blob` stages in one [`BlobStore::stage_chunks`] call, and `get_blob` reads in one
/// [`BlobStore::read_chunks`] call, at most (at least one chunk): what bounds their memory beside one chunk.
pub const WINDOW_BYTES: u64 = 32 << 20;

/// The most chunks in one window, whatever their size.
pub const WINDOW_MAX_CHUNKS: u32 = 64;

/// How long `put_blob` keeps retrying a bind whose outcome is unknown, by default (SPEC §9.4, ADR-0051).
pub const DEFAULT_BIND_BUDGET: Duration = Duration::from_secs(60);

/// The longest `bind_budget` `put_blob` accepts (SPEC §9.4). A cap holds across restarts, where a recorded maximum
/// would not. GC's grace period must be at least twice this, strictly above every budget: an attempt started just
/// before the deadline can land its `put_if_absent` after the budget ends, and a grace of only this long could sweep
/// those chunks while that write is still in flight. `gc` (ROADMAP 9.5.2, #108) rejects a shorter grace.
pub const MAX_BIND_BUDGET: Duration = Duration::from_hours(1);

/// What a blob is stored with beside its bytes (SPEC §9.1, §9.6), as [`Blobs::put_blob`] takes it: the facade's own
/// [`crate::PutBlobOptions`] converts to it (ROADMAP 10.1.15). Start from `PutBlobOptions::default()` and set the
/// fields you need.
///
#[cfg_attr(feature = "internal", doc = " ```")]
#[cfg_attr(not(feature = "internal"), doc = " ```ignore")]
/// use std::sync::Arc;
/// use persia::internal::blob::{Blobs, PutBlobOptions};
/// use persia_blob::MemoryBlobStore;
///
/// let blobs = Blobs::new(Arc::new(MemoryBlobStore::new()));
/// let options = PutBlobOptions {
///     mime: "image/png".into(),
///     expected_size: Some(4),
///     ..PutBlobOptions::default()
/// };
/// let (blob, _pins) = blobs.put_blob(&b"\x89PNG"[..], &options)?;
/// assert_eq!((blob.mime(), blob.size()), ("image/png", 4));
/// // Five bytes where four were promised: refused, nothing stored.
/// assert!(matches!(
///     blobs.put_blob(&b"\x89PNG!"[..], &options),
///     Err(persia_blob::Error::BlobSizeMismatch { .. })
/// ));
/// # Ok::<(), persia_blob::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutBlobOptions {
    /// The blob's MIME type: 1..=255 bytes of printable ASCII (SPEC §9.1). `application/octet-stream` by default.
    pub mime: String,
    /// The blob's user metadata (SPEC §9.1 limits). Searchable metadata belongs in document fields.
    pub user_meta: BTreeMap<String, String>,
    /// The id the caller expects the bytes to hash to (SHA-256, ADR-0002); a mismatch is `InvalidArgument` and
    /// stores nothing.
    pub expected_id: Option<BlobId>,
    /// The length in bytes the caller expects the whole blob to have; a mismatch is `InvalidArgument` and stores
    /// nothing. The reader is read at most one byte past it. A resume needs this or `expected_id`: a reader that ends
    /// where the kept part ends would otherwise store that shorter blob (ROADMAP 9.3.7).
    pub expected_size: Option<u64>,
    /// The chunk size to store a new blob with, at least 64 KiB (SPEC §9.2); 4 MiB by default. A blob already stored
    /// keeps its own.
    pub chunk_size: ChunkSize,
    /// How long a store whose outcome is unknown is retried, with backoff, before the call fails with `Transient`
    /// (storing again is safe: blobs are content-addressed); at least one attempt is made. 60 s by default, at most
    /// an hour.
    pub bind_budget: Duration,
    /// The upload to resume (SPEC §9.4): the token of an interrupted upload, with a reader that yields the blob from
    /// its start and `expected_id` or `expected_size` set. `None` (the default) starts a new upload. The local blob
    /// pack cannot resume: there, a token is `Unsupported` before any byte is read.
    pub resume: Option<ResumeToken>,
}

impl PutBlobOptions {
    /// The chunk size to store with, once every rule that needs no byte of the blob holds: a bad option reads, stages
    /// and creates nothing.
    pub(crate) fn check(&self) -> Result<ChunkSize> {
        // A resumed blob keeps the chunk size it was staged with: the chunk objects do not record it (SPEC §9.4).
        let chunk_size = self
            .resume
            .map_or(self.chunk_size, |token| token.chunk_size);
        if chunk_size.get() < ChunkSize::MIN {
            return Err(Error::ChunkSizeBelowMin {
                chunk_size: chunk_size.get(),
                min: ChunkSize::MIN,
            });
        }
        if self.bind_budget > MAX_BIND_BUDGET {
            return Err(Error::BindBudgetAboveMax {
                budget: self.bind_budget,
                max: MAX_BIND_BUDGET,
            });
        }
        // The rules of `mime` and `user_meta`, checked on an empty blob.
        reference(blob_id_of(&[]), 0, chunk_size, self)?;
        Ok(chunk_size)
    }
}

impl Default for PutBlobOptions {
    fn default() -> Self {
        Self {
            mime: DEFAULT_MIME.to_owned(),
            user_meta: BTreeMap::new(),
            expected_id: None,
            expected_size: None,
            chunk_size: ChunkSize::DEFAULT,
            bind_budget: DEFAULT_BIND_BUDGET,
            resume: None,
        }
    }
}

/// The writer's blob store with its pin set and upload ids (see the module docs).
///
#[cfg_attr(feature = "internal", doc = " ```")]
#[cfg_attr(not(feature = "internal"), doc = " ```ignore")]
/// use std::sync::Arc;
/// use persia::internal::blob::{Blobs, PutBlobOptions};
/// use persia_blob::{BlobStore, MemoryBlobStore, blob_id_of};
///
/// let blobs = Blobs::new(Arc::new(MemoryBlobStore::new()));
/// let (blob, pins) = blobs.put_blob(&b"hello, blobs"[..], &PutBlobOptions::default())?;
/// assert_eq!(blob.blob_id(), blob_id_of(b"hello, blobs"));
/// assert!(blobs.store().contains(&blob)?);
/// assert_eq!(blobs.get_blob_range(&blob, 7..12)?, b"blobs");
/// drop(pins); // nothing references the blob: GC may now collect it
/// # Ok::<(), persia_blob::Error>(())
/// ```
#[derive(Debug)]
pub struct Blobs<S: ?Sized> {
    pins: Arc<PinSet>,
    /// Shared by the clones of a handle, so they draw from one source.
    ids: Arc<Mutex<SegmentIds>>,
    clock: Arc<dyn RetryClock>,
    store: Arc<S>,
}

/// A second handle on the same store, pin set, upload ids and retry clock: what the embedded API's reads use beside
/// the writer, so a blob read pins in the set GC honors without taking the writer's lock (ROADMAP 10.1.3).
impl<S: ?Sized> Clone for Blobs<S> {
    fn clone(&self) -> Self {
        Self {
            pins: Arc::clone(&self.pins),
            ids: Arc::clone(&self.ids),
            clock: Arc::clone(&self.clock),
            store: Arc::clone(&self.store),
        }
    }
}

impl<S: BlobStore + ?Sized> Blobs<S> {
    /// The handle on `store`, drawing upload ids at random (SPEC §9.2: like a segment id, §8.7).
    pub fn new(store: Arc<S>) -> Self {
        Self::with_upload_ids(store, SegmentIds::random())
    }

    /// The handle on `store`, drawing upload ids from `ids` ([`SegmentIds::seeded`] in tests).
    pub fn with_upload_ids(store: Arc<S>, ids: SegmentIds) -> Self {
        Self {
            pins: Arc::new(PinSet::new()),
            ids: Arc::new(Mutex::new(ids)),
            clock: Arc::new(SystemRetryClock::new()),
            store,
        }
    }

    /// The same handle, with bind retries timed and waited through `clock`
    /// ([`ManualRetryClock`](super::retry::ManualRetryClock) in tests).
    #[must_use]
    pub fn with_retry_clock(mut self, clock: Arc<dyn RetryClock>) -> Self {
        self.clock = clock;
        self
    }

    /// The store.
    pub fn store(&self) -> &Arc<S> {
        &self.store
    }

    /// The pin set GC honors (SPEC §9.5).
    pub fn pin_set(&self) -> &Arc<PinSet> {
        &self.pins
    }

    /// Stores the blob `reader` yields (SPEC §9.2, §9.6) and returns its reference, with the bound blob's chunk size
    /// for a duplicate, and the pins of its upload id and blob id, which keep GC off them until dropped (SPEC §9.5).
    ///
    /// The upload id is pinned before any byte is read. A blob of at most [`SMALL_BLOB_MAX`] bytes is hashed whole,
    /// then stored and bound by [`BlobStore::bind_small`]; a larger one is cut by a [`Chunker`](persia_blob::Chunker) and staged a window
    /// at a time ([`WINDOW_BYTES`]). Once the reader ends the id is checked against `expected_id` and the size against
    /// `expected_size`, the id pinned, and the blob bound;
    /// a bind whose outcome is unknown is retried with the same manifest (with `bind_small` for a small blob), with
    /// backoff, within `bind_budget`, and its upload is never discarded. A duplicate's chunks, and a mismatched upload's, are discarded best-effort.
    ///
    /// **Resuming** (SPEC §9.4, ROADMAP 9.3.4, ADR-0053). On a store that can resume ([`BlobStore::resumable`]: the
    /// remote layout), a blob that fails after its upload staged chunks fails with [`Error::UploadInterrupted`],
    /// whose token a later call passes as [`PutBlobOptions::resume`] with a reader of the whole blob from its start
    /// and the whole blob's `expected_id` or `expected_size` (ROADMAP 9.3.7: a reader that ends where the kept run
    /// ends is otherwise a shorter blob nothing tells from the one staged).
    /// That call pins the token's upload before listing it ([`BlobStore::resume`]), reads past the bytes of the run
    /// of chunks it kept without uploading them (each checked against the staged chunk's CRC32C), and stages the
    /// rest under the same upload. The token's chunk size is the blob's, whatever `chunk_size` says. A chunk staged
    /// there with other bytes restarts it under a new upload id, pinned before its chunks are copied
    /// ([`BlobStore::restage`]), and so does a resume that writes no chunk the listing did not show (ROADMAP 9.3.6).
    /// A resume that fails again returns [`Error::UploadInterrupted`] with the upload it was staging then: after a
    /// conflict, the new upload, even when the copy was empty, since the token's upload holds other bytes there.
    ///
    /// A new upload asks the store for the blob once its bytes are hashed, before it stages what it still has in memory
    /// ([`BlobStore::find_bound`]; ROADMAP 13.0.31): one that is bound is returned, and nothing more is written.
    ///
    /// A token is not checked against the store ([`ResumeToken`]). Its upload listed empty (an unknown upload id, a
    /// token of another prefix or bucket, an upload GC swept) starts the blob from chunk 0 under the token's upload
    /// id (an empty blob writes no chunk, so the 9.3.6 restage binds it under a new upload id, with no chunk).
    /// Chunks there that the resume does not keep but would write other bytes over (of another chunk size than the
    /// token's, or a short chunk 0) conflict: the upload restarts under a new upload id, and the old chunks are left to
    /// GC. Full chunks of the token's chunk size that are not the reader's bytes are [`Error::InvalidResume`], with
    /// nothing staged: such a blob is stored by a new upload (`resume: None`).
    ///
    /// The 9.3.6 restage has a cost: a resume of an upload whose chunks are all staged already (after a bind that
    /// failed with a known outcome, say) re-reads every chunk before its last window and uploads it again under the
    /// new id, besides the re-read every resume makes of its kept run. A resume with an empty kept run of a blob of at
    /// most [`SMALL_BLOB_MAX`] bytes is stored chunked (staged, then bound), not inline: only a new upload takes the
    /// small path. A resume never discards the token's upload (a replayed token's may be bound to another blob), only
    /// one it restaged to, on a duplicate or an `expected_id` mismatch; GC takes the token's.
    ///
    /// # Errors
    /// - [`Error::ChunkSizeBelowMin`] for a chunk size below [`ChunkSize::MIN`], however it was built (the token's
    ///   when resuming), and [`Error::InvalidBlobRef`] for an invalid `mime` or `user_meta`, and
    ///   [`Error::BindBudgetAboveMax`] for a `bind_budget` above [`MAX_BIND_BUDGET`], before any byte is read;
    /// - [`Error::ResumeUnchecked`] for a `resume` with neither `expected_id` nor `expected_size`, before any byte is
    ///   read or written and before the store is asked to resume (ROADMAP 9.3.7);
    /// - [`Error::ResumeUnsupported`] for a `resume` on a store that cannot resume, before any byte is read;
    /// - [`Error::UploadInterrupted`], on a store that can resume, for a reader failure ([`Error::Read`]) or a store
    ///   error ([`Error::Storage`], [`Error::StagedChunkConflict`], [`Error::Corrupt`] while staging or restaging)
    ///   once the upload attempted a chunk write, or while resuming, and for a bind that failed with a store error and
    ///   a known outcome (nothing bound); never for a small blob, which stages nothing. The other errors below are
    ///   never wrapped;
    /// - [`Error::Read`] when the reader fails, [`Error::InvalidChunking`] for a blob of more than `u32::MAX` chunks;
    /// - [`Error::InvalidResume`] when the reader of a resume ends inside the kept run or is not the blob the upload
    ///   staged there (nothing staged);
    /// - [`Error::BlobSizeMismatch`] when the reader yields more than `expected_size` bytes (found at the extra byte,
    ///   which is the last one read), else [`Error::BlobIdMismatch`] when the bytes do not hash to `expected_id`, then
    ///   [`Error::BlobSizeMismatch`] when they are fewer than `expected_size`; both are checked before the last window
    ///   is staged and before a resume's restage, and nothing is bound either way;
    /// - an error with [`Error::is_bind_outcome_unknown`] when the outcome stayed unknown for the whole `bind_budget`: the blob may be
    ///   bound later, and nothing references it (its upload is left to GC). Also before the budget runs out when the
    ///   store refuses every write until it is reopened: that error has [`Error::is_store_poisoned`] too, and only
    ///   reopening the store tells whether the blob was bound (ROADMAP 9.4.7);
    /// - [`Error::Corrupt`] when the manifest bound under the id does not name it or another size;
    /// - the store's errors, after which nothing this call returned references the blob.
    pub fn put_blob(&self, reader: impl Read, options: &PutBlobOptions) -> Result<(BlobRef, Pins)> {
        let chunk_size = options.check()?;
        if let Some(token) = options.resume {
            // ROADMAP 9.3.7: a reader that ends where the kept run ends is a whole, shorter blob; only the caller's
            // id or size tells it from the one the upload staged.
            if options.expected_id.is_none() && options.expected_size.is_none() {
                return Err(Error::ResumeUnchecked);
            }
            return self.put_resumed(reader, token, options);
        }
        let upload_id = UploadId::new(self.next_upload_id());
        // SPEC §9.5: pinned before the first chunk write.
        let mut pins = self.pins.pin([Pinned::Upload(upload_id)]);

        // ROADMAP 9.3.7: a reader longer than `expected_size` is read one byte past it, never further.
        let mut reader = reader.take(size_bound(options));
        let mut head = Vec::new();
        (&mut reader)
            .take(SMALL_BLOB_MAX.saturating_add(1))
            .read_to_end(&mut head)
            .map_err(Error::Read)?;
        let small = u64::try_from(head.len()).is_ok_and(|len| len <= SMALL_BLOB_MAX);
        let (manifest, outcome) = if small {
            let (crcs, blob) = chunk_crcs(&head[..], chunk_size, |_| Ok(()))?;
            self.check_expected(&blob, upload_id, options, false)?;
            let manifest =
                BlobManifest::new(blob.blob_id, blob.size, blob.chunk_size, upload_id, crcs)?;
            let outcome = match self.find_bound(&manifest, &mut pins)? {
                Some(bound) => (Ok(bound), false),
                // An unknown outcome is retried with `bind_small` and the same bytes, never `bind` (the contract).
                None => self.bind(upload_id, options, || {
                    self.store.bind_small(&manifest, &head)
                }),
            };
            (manifest, outcome)
        } else {
            // ADR-0053: what a later `put_blob` resumes with, once a chunk write was attempted (a store that cannot
            // resume has none).
            let token = self.store.resumable().then_some(ResumeToken {
                upload_id,
                chunk_size,
            });
            let mut attempted = false;
            let window = window_chunks(chunk_size);
            let mut staged: Vec<Chunk> = Vec::new();
            let bytes = io::Cursor::new(head).chain(reader);
            let (crcs, blob) = chunk_crcs(bytes, chunk_size, |chunk| {
                // Nothing past the blob the caller expects is staged.
                if let Some(e) = past_expected(&chunk, chunk_size, options) {
                    return Err(e);
                }
                staged.push(chunk);
                if staged.len() >= window {
                    attempted = true;
                    self.stage(upload_id, &mut staged)?;
                }
                Ok(())
            })
            .map_err(|e| {
                if matches!(e, Error::BlobSizeMismatch { .. }) {
                    self.discard(upload_id);
                }
                interrupted(token.filter(|_| attempted), e)
            })?;
            // Checked before the last window is staged: a mismatch stages nothing more.
            self.check_expected(&blob, upload_id, options, true)?;
            let manifest =
                BlobManifest::new(blob.blob_id, blob.size, blob.chunk_size, upload_id, crcs)?;
            let outcome = if let Some(bound) = self.find_bound(&manifest, &mut pins)? {
                (Ok(bound), false)
            } else {
                // The last window: a chunk write is attempted only when it holds a chunk.
                let attempted = attempted || !staged.is_empty();
                self.stage(upload_id, &mut staged)
                    .map_err(|e| interrupted(token.filter(|_| attempted), e))?;
                self.bind(upload_id, options, || self.store.bind(&manifest))
            };
            (manifest, bind_interrupted(token, outcome))
        };
        let blob_ref = self.bound(&manifest, outcome, options, &mut pins, true)?;
        Ok((blob_ref, pins))
    }

    /// Pins the blob `blob_ref` refers to, then checks that this store holds it ([`BlobStore::contains`]): what
    /// `put(doc, blob)` does with a `BlobRef` it was given, before it logs the document, and what the embedded API's
    /// `get_blob` does with the reference it is given (SPEC §9.6). `None` when the store does not hold it (and nothing
    /// stays pinned). The reference is the caller's input, so it is checked with [`BlobManifest::check_given_ref`]
    /// (ROADMAP 10.1.33).
    ///
    /// # Errors
    /// As [`BlobStore::contains`]: [`Error::BlobRefMismatch`] when the manifest bound under the id has another size or
    /// chunk size than `blob_ref`, [`Error::Corrupt`] when it names another blob.
    pub fn pin_contained(&self, blob_ref: &BlobRef) -> Result<Option<Pins>> {
        // Pinned before the lookup (SPEC §9.5), so GC cannot sweep it between the check and the document's log. The
        // lookup is `BlobStore::contains`'s (the manifest, checked against the reference), and pins the upload the
        // manifest names too, so its chunks are pinned beside it (ADR-0051 item 5).
        let mut pins = self.pins.pin([Pinned::Blob(blob_ref.blob_id())]);
        let Some(manifest) = self.store.manifest(blob_ref.blob_id())? else {
            return Ok(None);
        };
        manifest.check_given_ref(blob_ref)?;
        pins.add(Pinned::Upload(manifest.upload_id()));
        Ok(Some(pins))
    }

    /// Bytes `range` of the blob `blob_ref` refers to (SPEC §9.6), every chunk read checked ([`read_range`]). The
    /// blob is pinned while it is read, so a GC sweep cannot take it halfway (SPEC §9.5).
    ///
    /// # Errors
    /// As [`read_range`]: [`Error::BlobNotFound`], [`Error::BlobRefMismatch`], [`Error::RangeOutOfBounds`],
    /// [`Error::Corrupt`], the store's.
    pub fn get_blob_range(&self, blob_ref: &BlobRef, range: Range<u64>) -> Result<Vec<u8>> {
        // A blob pin alone protects its chunks too: the sweep keeps an upload a pinned blob's manifest names
        // (ADR-0051 item 5).
        let _pins = self.pins.pin([Pinned::Blob(blob_ref.blob_id())]);
        read_range(&*self.store, blob_ref, range)
    }

    /// A reader of the whole blob `blob_ref` refers to (SPEC §9.6 `get_blob`), which reads it a window of chunks at
    /// a time ([`WINDOW_BYTES`]), each checked, never the whole blob at once. The manifest is looked up and checked
    /// once, here; every window reads by it ([`read_manifest_range_into`], with one window buffer
    /// and one store scratch buffer for the whole stream). The reader pins the blob and its upload until
    /// it is dropped, so a GC sweep never takes a blob mid-stream (SPEC §9.5).
    ///
    /// # Errors
    /// [`Error::BlobNotFound`] when the id is not bound, [`Error::BlobRefMismatch`] when its manifest has another
    /// size or chunk size than `blob_ref` (the caller's, ROADMAP 10.1.33), [`Error::Corrupt`] when it names another
    /// blob, or the store's errors. Errors while reading come from [`Read::read`] as [`io::Error`]s whose
    /// inner error is the [`Error`].
    pub fn get_blob(&self, blob_ref: &BlobRef) -> Result<BlobReader<'_, S>> {
        // Pinned before the lookup, and its upload after it, as `pin_contained` does (ADR-0051 item 5).
        let mut pins = self.pins.pin([Pinned::Blob(blob_ref.blob_id())]);
        let Some(manifest) = self.store.manifest(blob_ref.blob_id())? else {
            return Err(Error::BlobNotFound {
                blob_id: blob_ref.blob_id(),
            });
        };
        manifest.check_given_ref(blob_ref)?;
        pins.add(Pinned::Upload(manifest.upload_id()));
        let chunk = u64::from(manifest.chunk_size().get());
        let window = chunk.saturating_mul(u64::from(window_chunk_count(manifest.chunk_size())));
        Ok(BlobReader {
            store: &*self.store,
            blob_ref: blob_ref.clone(),
            manifest,
            window,
            offset: 0,
            buf: Vec::new(),
            pos: 0,
            scratch: Vec::new(),
            _pins: pins,
        })
    }

    fn next_upload_id(&self) -> u128 {
        // The generator's state is one counter: a panic elsewhere leaves it usable.
        self.ids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next_id()
    }

    /// Pins `manifest`'s blob, then asks the store whether it holds it already ([`BlobStore::find_bound`]), before the
    /// bytes in memory are staged: a blob of fewer chunks than a window is then not written again (ROADMAP 13.0.31). Pinned
    /// before the look-up (SPEC §9.5), so that GC does not take the blob between the answer and its document.
    fn find_bound(&self, manifest: &BlobManifest, pins: &mut Pins) -> Result<Option<BindOutcome>> {
        pins.add(Pinned::Blob(manifest.blob_id()));
        let bound = self.store.find_bound(manifest.blob_id())?;
        Ok(bound.map(BindOutcome::AlreadyBound))
    }

    /// Stages `chunks` (consecutive, from the first one's index) in one call, then empties it.
    fn stage(&self, upload_id: UploadId, chunks: &mut Vec<Chunk>) -> Result<()> {
        let Some(first) = chunks.first().map(Chunk::index) else {
            return Ok(());
        };
        let bytes: Vec<&[u8]> = chunks.iter().map(Chunk::bytes).collect();
        // A failed stage leaves the upload's chunks: GC (or a resume, ROADMAP 9.3.2) takes them.
        self.store.stage_chunks(upload_id, first, &bytes)?;
        chunks.clear();
        Ok(())
    }

    /// Checks the blob read against `expected_id` and `expected_size` ([`expected`]), before the last window is staged
    /// or anything restaged; a mismatch discards the upload when it `staged` chunks this call owns (the small path
    /// stages nothing before `bind_small`; a resume passes `false` for the token's upload, which may be bound to
    /// another blob, ADR-0053).
    fn check_expected(
        &self,
        blob: &persia_blob::ChunkedBlob,
        upload_id: UploadId,
        options: &PutBlobOptions,
        staged: bool,
    ) -> Result<()> {
        expected(blob, options).inspect_err(|_| {
            if staged {
                self.discard(upload_id);
            }
        })
    }

    /// `bind` called until its outcome is known (SPEC §9.4, ADR-0051 item 3), with whether an outcome was ever
    /// unknown, after which the upload is never discarded. A plain error ends the loop only while no attempt was
    /// unknown; after one, an error is no answer (the earlier write may still land), so the loop goes on. Attempts
    /// are spaced by [`backoff`]; no attempt starts at or after `options.bind_budget` past the first (a wait that
    /// would reach that deadline is not waited), and the unknown error is returned then. At least one attempt is made.
    /// An unknown outcome from a store that refuses every write until reopened ([`Error::is_store_poisoned`]), or such
    /// a store's error after an unknown outcome, ends the loop at once, still unknown ([`still_unknown`]).
    fn bind(
        &self,
        upload_id: UploadId,
        options: &PutBlobOptions,
        bind: impl Fn() -> Result<BindOutcome>,
    ) -> (Result<BindOutcome>, bool) {
        let start = self.clock.now();
        // The budget left now; `None` once it is used up: no attempt starts at or after the deadline.
        let left = || {
            let elapsed = self.clock.now().saturating_sub(start);
            options
                .bind_budget
                .checked_sub(elapsed)
                .filter(|l| !l.is_zero())
        };
        let give_up = |unknown: Option<Error>| {
            let unknown =
                unknown.unwrap_or_else(|| Error::BindOutcomeUnknown("no attempt answered".into()));
            (Err(unknown), true)
        };
        let mut unknown: Option<Error> = None;
        let mut attempt = 0_u32;
        loop {
            match bind() {
                Ok(outcome) => return (Ok(outcome), unknown.is_some()),
                // A store that refuses every write until it is reopened (the pack after a failed sync, SPEC §4.5)
                // answers nothing more on this handle: the outcome stays unknown, so the retry ends now instead of at
                // the end of the budget (ROADMAP 9.4.7, ADR-0051 item 3). Only a reopen tells what was bound.
                Err(e)
                    if e.is_store_poisoned()
                        && (unknown.is_some() || e.is_bind_outcome_unknown()) =>
                {
                    return (Err(still_unknown(e, unknown.as_ref())), true);
                }
                Err(e) if e.is_bind_outcome_unknown() => unknown = Some(e),
                Err(e) if unknown.is_none() => return (Err(e), false),
                // Still unknown: this answer says nothing of the earlier attempt's write.
                Err(_) => {}
            }
            // A wait that reaches the deadline would only end in giving up: give up now.
            let wait = backoff(upload_id.get(), attempt);
            if left().is_none_or(|left| wait >= left) {
                return give_up(unknown);
            }
            self.clock.sleep(wait);
            // The wait may have taken longer than asked: checked again before the next attempt starts.
            if left().is_none() {
                return give_up(unknown);
            }
            attempt = attempt.saturating_add(1);
        }
    }

    /// The `BlobRef` of a bound blob, from `bind`'s outcome (SPEC §9.2: a duplicate carries the bound chunk size).
    /// A duplicate discards `manifest`'s upload only when `owned`: this call created it. A resume does not own the
    /// token's upload, which a replayed token may have bound to another blob: GC takes it (ADR-0053).
    fn bound(
        &self,
        manifest: &BlobManifest,
        (outcome, unknown): (Result<BindOutcome>, bool),
        options: &PutBlobOptions,
        pins: &mut Pins,
        owned: bool,
    ) -> Result<BlobRef> {
        match outcome? {
            BindOutcome::Bound => reference(
                manifest.blob_id(),
                manifest.size(),
                manifest.chunk_size(),
                options,
            ),
            BindOutcome::AlreadyBound(bound) => {
                bound.check_blob_id(manifest.blob_id())?;
                if bound.size() != manifest.size() {
                    return Err(Error::Corrupt {
                        encoding: "blob manifest",
                        what: "the manifest bound under the id has another size than the blob's bytes",
                    });
                }
                // The bound manifest may be this upload's own, from an attempt whose outcome was unknown: its chunks
                // are the blob's then. After an unknown outcome nothing is discarded anyway (SPEC §9.4).
                // The bound blob's chunks are under its own upload: pinned beside its id (ADR-0051 item 5).
                if bound.upload_id() != manifest.upload_id() {
                    pins.add(Pinned::Upload(bound.upload_id()));
                }
                if owned && !unknown && bound.upload_id() != manifest.upload_id() {
                    self.discard(manifest.upload_id());
                }
                reference(bound.blob_id(), bound.size(), bound.chunk_size(), options)
            }
        }
    }

    /// Discards `upload_id`'s chunks, best-effort (SPEC §9.2: GC is the backstop).
    fn discard(&self, upload_id: UploadId) {
        if let Err(error) = self.store.discard_upload(upload_id) {
            tracing::warn!(
                %upload_id,
                error = %crate::error::causes(&error),
                "discarding a blob upload failed; GC will reclaim its chunks"
            );
        }
    }
}

/// `poisoned` (an error with [`Error::is_store_poisoned`]) as an unknown outcome: itself when it already is one, or
/// wrapped in [`Error::BindOutcomeUnknown`], so the caller learns both that nothing is known and that the store must
/// be reopened. The earlier unknown outcome, if any, holds the root cause (the failed sync): it is logged, since the
/// returned error must carry the poisoned refusal for [`Error::is_store_poisoned`] to hold.
fn still_unknown(poisoned: Error, first: Option<&Error>) -> Error {
    if let Some(first) = first {
        tracing::warn!(
            error = %crate::error::causes(first),
            "a blob bind's outcome is unknown and its store refuses every write until reopened"
        );
    }
    if poisoned.is_bind_outcome_unknown() {
        poisoned
    } else {
        Error::BindOutcomeUnknown(Box::new(poisoned))
    }
}

/// `e` as [`Error::UploadInterrupted`] with `token` when a later `put_blob` can resume after it (ADR-0053): the
/// caller's reader failed, or the store failed to stage, restage or list (a backend error, a chunk staged with other
/// bytes, a staged chunk gone or changed). Not when `token` is `None` (a store that cannot resume, or nothing staged
/// yet), nor for a caller's error ([`Error::InvalidResume`], [`Error::InvalidChunking`], ...), which a resume repeats.
fn interrupted(token: Option<ResumeToken>, e: Error) -> Error {
    match token {
        Some(token)
            if matches!(
                e,
                Error::Read(_)
                    | Error::Storage(_)
                    | Error::StagedChunkConflict { .. }
                    | Error::Corrupt { .. }
            ) =>
        {
            Error::UploadInterrupted {
                token,
                source: Box::new(e),
            }
        }
        _ => e,
    }
}

/// `bind`'s outcome, its failure as [`Error::UploadInterrupted`] when it is a backend error whose outcome is known
/// (nothing was bound, so the chunks are still the upload's). An unknown outcome is never wrapped: the blob may be
/// bound later, and the caller must not take it for a failure it can resume (SPEC §9.4). Nor is a corrupt bound
/// manifest, which a resume would find again.
fn bind_interrupted(
    token: Option<ResumeToken>,
    (outcome, unknown): (Result<BindOutcome>, bool),
) -> (Result<BindOutcome>, bool) {
    match (token, outcome) {
        (Some(token), Err(e @ Error::Storage(_))) if !unknown => (
            Err(Error::UploadInterrupted {
                token,
                source: Box::new(e),
            }),
            false,
        ),
        (_, outcome) => (outcome, unknown),
    }
}

/// The CRC32C of each chunk of the blob `reader` yields, and its summary; `sink` gets each chunk in order.
fn chunk_crcs(
    reader: impl Read,
    chunk_size: ChunkSize,
    mut sink: impl FnMut(Chunk) -> Result<()>,
) -> Result<(Vec<u32>, persia_blob::ChunkedBlob)> {
    let mut crcs = Vec::new();
    let blob = persia_blob::chunk_all(reader, chunk_size, |chunk| {
        crcs.push(chunk.crc32c());
        sink(chunk)
    })?;
    Ok((crcs, blob))
}

/// How many bytes `put_blob` reads of its reader: one past `expected_size` when one is given (ROADMAP 9.3.7), so a
/// longer reader is found without reading or staging the rest.
fn size_bound(options: &PutBlobOptions) -> u64 {
    options
        .expected_size
        .map_or(u64::MAX, |size| size.saturating_add(1))
}

/// A blob's reader with the bytes read already that [`Blobs::put_blob`] reads before its first write: a whole blob, or
/// the first window of a longer one. What is read of it is freed, so the upload holds no second window.
pub(crate) struct ReadAhead<R> {
    read: VecDeque<io::Cursor<Vec<u8>>>,
    /// `None` once it ended: it is not asked again.
    rest: Option<R>,
}

impl<R: Read> ReadAhead<R> {
    /// How many bytes are freed at a time.
    const BLOCK: u64 = 1 << 20;

    /// # Errors
    /// The option errors of [`Blobs::put_blob`], before anything is read, and [`Error::Read`].
    pub(crate) fn of(mut reader: R, options: &PutBlobOptions) -> Result<Self> {
        let chunk_size = options.check()?;
        let window = u64::from(window_chunk_count(chunk_size)) * u64::from(chunk_size.get());
        let mut left = window.min(size_bound(options));
        let mut read = VecDeque::new();
        while left > 0 {
            let len = left.min(Self::BLOCK);
            let mut block = Vec::new();
            (&mut reader)
                .take(len)
                .read_to_end(&mut block)
                .map_err(Error::Read)?;
            let ended = u64::try_from(block.len()) != Ok(len);
            read.push_back(io::Cursor::new(block));
            if ended {
                return Ok(Self { read, rest: None });
            }
            left -= len;
        }
        Ok(Self {
            read,
            rest: Some(reader),
        })
    }
}

impl<R: Read> Read for ReadAhead<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while let Some(block) = self.read.front_mut() {
            let n = block.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            self.read.pop_front();
        }
        self.rest.as_mut().map_or(Ok(0), |rest| rest.read(buf))
    }
}

/// The blob read against `expected_id` and `expected_size` (SPEC §9.6, ROADMAP 9.3.7). A reader longer than
/// `expected_size` was cut one byte past it ([`size_bound`]), so its id is a prefix's: that is a size mismatch, found
/// first. Otherwise the id is checked first, then the size.
fn expected(blob: &persia_blob::ChunkedBlob, options: &PutBlobOptions) -> Result<()> {
    let size_mismatch = |expected| Error::BlobSizeMismatch {
        expected,
        actual: blob.size,
    };
    if let Some(expected) = options.expected_size
        && blob.size > expected
    {
        return Err(size_mismatch(expected));
    }
    if let Some(expected) = options.expected_id
        && expected != blob.blob_id
    {
        return Err(Error::BlobIdMismatch {
            expected,
            actual: blob.blob_id,
        });
    }
    match options.expected_size {
        Some(expected) if expected != blob.size => Err(size_mismatch(expected)),
        _ => Ok(()),
    }
}

/// [`Error::BlobSizeMismatch`] when `chunk` ends past `expected_size`: the reader is longer than the blob the caller
/// expects, and nothing from here on is staged. `actual` is what was read, at most one byte past `expected_size`.
fn past_expected(chunk: &Chunk, chunk_size: ChunkSize, options: &PutBlobOptions) -> Option<Error> {
    let expected = options.expected_size?;
    let end = u64::from(chunk.index())
        .checked_mul(u64::from(chunk_size.get()))
        .and_then(|start| start.checked_add(u64::try_from(chunk.bytes().len()).ok()?));
    match end {
        Some(end) if end <= expected => None,
        end => Some(Error::BlobSizeMismatch {
            expected,
            actual: end.unwrap_or(u64::MAX),
        }),
    }
}

/// The `BlobRef` of the blob `blob_id` with `options`' `mime` and `user_meta`.
fn reference(
    blob_id: BlobId,
    size: u64,
    chunk_size: ChunkSize,
    options: &PutBlobOptions,
) -> Result<BlobRef> {
    BlobRef::new(
        blob_id,
        size,
        options.mime.clone(),
        chunk_size.get(),
        options.user_meta.clone(),
    )
    .map_err(Error::InvalidBlobRef)
}

/// How many chunks of `chunk_size` make a window: [`WINDOW_BYTES`] of them, at least one, at most
/// [`WINDOW_MAX_CHUNKS`].
fn window_chunk_count(chunk_size: ChunkSize) -> u32 {
    u32::try_from(WINDOW_BYTES / u64::from(chunk_size.get()))
        .unwrap_or(WINDOW_MAX_CHUNKS)
        .clamp(1, WINDOW_MAX_CHUNKS)
}

fn window_chunks(chunk_size: ChunkSize) -> usize {
    usize::try_from(window_chunk_count(chunk_size)).unwrap_or(1)
}

/// A blob being read (from [`Blobs::get_blob`]): one window of checked chunks in memory at a time.
#[derive(Debug)]
pub struct BlobReader<'a, S: ?Sized> {
    store: &'a S,
    blob_ref: BlobRef,
    /// Its manifest, looked up and checked against `blob_ref` once, at open: every window reads by it.
    manifest: BlobManifest,
    /// Bytes per window: a whole number of chunks.
    window: u64,
    /// Where the next window starts.
    offset: u64,
    buf: Vec<u8>,
    pos: usize,
    /// The store's read buffer (`BlobStore::read_chunks_checked`), kept for the stream: at most one chunk frame.
    scratch: Vec<u8>,
    /// The blob and its upload, pinned while the stream lives (SPEC §9.5).
    _pins: Pins,
}

impl<S: ?Sized> BlobReader<'_, S> {
    /// The reference of the blob being read.
    pub fn blob_ref(&self) -> &BlobRef {
        &self.blob_ref
    }
}

impl<S: BlobStore + ?Sized> Read for BlobReader<'_, S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.buf.len() {
            let size = self.blob_ref.size();
            if self.offset >= size || out.is_empty() {
                return Ok(0);
            }
            let end = self.offset.saturating_add(self.window).min(size);
            // The window buffer and the store's scratch are kept across windows: neither is allocated (nor, for a
            // pack read with `pread`, zero-filled) again (ROADMAP 9.2.9).
            self.buf.clear();
            self.pos = 0;
            read_manifest_range_into(
                self.store,
                &self.manifest,
                self.offset..end,
                &mut self.scratch,
                &mut self.buf,
            )
            .map_err(|e| {
                self.buf.clear();
                io::Error::other(e)
            })?;
            self.offset = end;
            self.pos = 0;
        }
        let rest = self.buf.get(self.pos..).unwrap_or_default();
        let n = rest.len().min(out.len());
        if let (Some(to), Some(from)) = (out.get_mut(..n), rest.get(..n)) {
            to.copy_from_slice(from);
        }
        self.pos = self.pos.saturating_add(n);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_a_whole_number_of_chunks_within_its_bounds() {
        let count = |c| window_chunk_count(ChunkSize::new(c).unwrap());
        assert_eq!(count(4 << 20), 8);
        assert_eq!(count(ChunkSize::MAX), 1);
        assert_eq!(count(ChunkSize::MIN), WINDOW_MAX_CHUNKS);
    }

    /// Yields `data`, a few thousand bytes at a time, and fails when it is asked again after its end.
    struct Once<'a> {
        data: &'a [u8],
        given: &'a std::cell::Cell<usize>,
        ended: bool,
    }

    impl Read for Once<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert!(!self.ended, "asked again after its end");
            let most = buf.len().min(5_000);
            let n = self.data.read(&mut buf[..most])?;
            self.ended = n == 0;
            self.given.set(self.given.get() + n);
            Ok(n)
        }
    }

    /// What is read before the first write: the whole blob, or one window of it, and never past `expected_size` and one
    /// byte. The bytes come out as they went in, and what was read is freed on the way.
    #[test]
    fn a_read_ahead_is_a_window_at_most_and_yields_the_same_bytes() {
        let window = (WINDOW_MAX_CHUNKS * ChunkSize::MIN) as usize;
        for (len, expected_size, ahead) in [
            (0, None, 0),
            (100, None, 100),
            (1 << 20, None, 1 << 20),
            (window, None, window),
            (window + 7_000, None, window),
            (window, Some(9), 10),
            (9, Some(9), 9),
        ] {
            let data: Vec<u8> = (0..len)
                .map(|i| ((i / 1_000 + i) % 251).try_into().unwrap())
                .collect();
            let given = std::cell::Cell::new(0);
            let options = PutBlobOptions {
                chunk_size: ChunkSize::new(ChunkSize::MIN).unwrap(),
                expected_size,
                ..PutBlobOptions::default()
            };
            let reader = Once {
                data: &data,
                given: &given,
                ended: false,
            };
            let mut read = ReadAhead::of(reader, &options).unwrap();
            assert_eq!(given.get(), ahead, "{len} {expected_size:?}");
            let bound = usize::try_from(size_bound(&options)).unwrap_or(usize::MAX);
            let mut bytes = Vec::new();
            (&mut read)
                .take(size_bound(&options))
                .read_to_end(&mut bytes)
                .unwrap();
            assert!(bytes == data[..len.min(bound)], "{len} {expected_size:?}");
            assert!(read.read.len() <= 1, "what was read is freed");
        }
    }
}
