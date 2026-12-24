//! The cloud storage backends of Persia DB: S3, GCS and Azure Blob Storage behind the synchronous
//! [`Storage`](persia_storage::Storage) trait (SPEC §10.1.2, ADR-0078; ROADMAP 12.1.1).
//!
//! [`CloudStorage`] is opened from a [`CloudUrl`](persia_storage::CloudUrl) (SPEC §10.2) and [`CloudOptions`]. Its
//! I/O runs on a private runtime that a thread of the store's own builds, drives and drops, so a caller never runs a
//! runtime and this crate's API names none, nor any type of the HTTP and object-store libraries under it. It is not an
//! embedded crate: no crate of the embedded stack depends on it yet (ROADMAP 12.1.13).
//!
//! ```
//! use persia_cloud::{CloudOptions, CloudStorage};
//! use persia_storage::{CloudUrl, Key, PutOutcome, Storage};
//!
//! // Opening makes no request: the first call does.
//! let url = CloudUrl::parse("s3://my-bucket/apps/search")?;
//! let _store = CloudStorage::open(&url, CloudOptions::new().region("eu-west-1"))?;
//!
//! // The same API over an in-memory stand-in, as the tests use it.
//! let store = CloudStorage::in_memory(&url, CloudOptions::new())?;
//! let key = Key::new("manifests/00000000000000000001.mf")?;
//! assert_eq!(store.put_if_absent(&key, "m1".into())?, PutOutcome::Created);
//! assert_eq!(store.get(&key)?, "m1");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
// Sizes come from the network: arithmetic must be checked (CLAUDE.md).
#![deny(clippy::arithmetic_side_effects)]
#![cfg_attr(test, allow(clippy::arithmetic_side_effects))]

mod driver;
mod errors;
mod http;
mod options;
mod service;
mod store;

pub use options::CloudOptions;
pub use store::{CloudStorage, OpenError};
