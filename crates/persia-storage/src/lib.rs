//! Storage trait and backends (memory, local file) for Persia DB (SPEC §10). Object-store backends are ROADMAP M12;
//! the URLs that name them parse already ([`CloudUrl`]).
//!
//! Objects are named by validated [`Key`]s; every failure is an [`Error`] with one [`ErrorKind`].
// `deny`, not `forbid`: the container's mapped-read module must be able to `allow` it (ADR-0010, ADR-0017).
#![deny(unsafe_code)]
// Offsets and lengths come from disk and the network: arithmetic must be checked (ROADMAP 1.1.5).
#![deny(clippy::arithmetic_side_effects)]
#![cfg_attr(test, allow(clippy::arithmetic_side_effects))]
// Sizes and offsets convert with `From`, `persia_format::widen` or `try_from`, never a silent `as` (CLAUDE.md checked
// ops, ROADMAP 0.6.5).
#![cfg_attr(not(test), deny(clippy::as_conversions))]

mod causes;
pub mod container;
pub mod error;
pub mod faulty;
pub mod key;
pub mod local;
pub mod memory;
pub mod meta;
pub mod retry;
mod side;
pub mod storage;
mod sys;
pub mod traced;
pub mod url;
pub mod vfs;

pub use error::{BoxError, Error, ErrorKind, Op, Result};
pub use key::{InvalidKey, Key, KeyDefect, KeyPrefix};
pub use local::LocalStorage;
pub use memory::MemoryStorage;
pub use meta::{Capabilities, ObjectMeta, ObjectVersion, PutOutcome};
/// The bytes [`Storage::get_range`] returns: re-exported so a backend outside this crate (`persia-cloud`) names it without
/// depending on `persia-format`.
pub use persia_format::ByteSource;
pub use side::{InUse, SideFile, SideFileKind};
pub use storage::{Storage, check_range, range_source};
pub use traced::TracedStorage;
pub use url::{CloudProvider, CloudUrl, InvalidUrl, UrlDefect};
