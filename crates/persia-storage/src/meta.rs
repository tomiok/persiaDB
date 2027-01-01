//! Values returned by [`Storage`](crate::Storage) operations (SPEC §10.1).

use std::time::SystemTime;

use crate::key::Key;

/// One object found by [`Storage::list`](crate::Storage::list).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjectMeta {
    /// The object's key.
    pub key: Key,
    /// The object's length in bytes.
    pub size: u64,
    /// When the object's current bytes were written, by the backend's clock (SPEC §10.1): what a sweep measures a grace
    /// period from (SPEC §9.5, ROADMAP 9.5.2). `None` when the backend cannot tell; a sweep never takes an unknown age
    /// for an expired one. Memory: the time of the write that created the bytes, from its [`Clock`](crate::retry::Clock);
    /// local: the file's modification time; object stores: their `Last-Modified`.
    pub last_modified: Option<SystemTime>,
}

/// Result of [`Storage::put_if_absent`](crate::Storage::put_if_absent), the commit primitive (SPEC §10.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use = "AlreadyExists means another writer won: the data was not written"]
pub enum PutOutcome {
    /// The object did not exist and now holds the data.
    Created,
    /// An object already existed under the key and was left unchanged.
    AlreadyExists,
}

/// Names one state of one object, for [`Storage::put_if_version`](crate::Storage::put_if_version): the provider's `ETag`
/// (S3, Azure) or generation (GCS). Opaque: it is only ever given back to the store it came from.
///
/// On S3 two writes of equal bytes can have the same version, so a caller that needs every update seen writes bytes
/// that never repeat (the lease's `renewal` counter, SPEC §11.3).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjectVersion(String);

impl ObjectVersion {
    /// The version a backend calls `text`.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The backend's text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a backend guarantees beyond the base contract of [`Storage`](crate::Storage) (SPEC §10.1).
///
/// The default is the weakest backend: no guarantees.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)] // independent flags, like a feature set
pub struct Capabilities {
    /// `put_if_absent` is atomic. Without it the backend returns `Unsupported` and cannot host the remote commit
    /// protocol (SPEC §10.4).
    pub conditional_put: bool,
    /// `get_versioned` and `put_if_version` work and the second is atomic. Without it they are `Unsupported` and the
    /// backend cannot hold a writer lease (SPEC §11.3).
    pub compare_and_swap: bool,
    /// `list` sees every object whose `put` has returned (read-after-write listing).
    pub strong_list: bool,
    /// Objects can be appended to in place (e.g. a local file), so a WAL need not be one object per batch.
    pub append: bool,
}
