//! The cloud storage backends of Persia DB: S3, GCS and Azure Blob Storage behind the synchronous
//! [`Storage`](persia_storage::Storage) trait (SPEC §10.1.2, ADR-0078; ROADMAP 12.1.1).
//!
//! [`CloudStorage`] is opened from a [`CloudUrl`](persia_storage::CloudUrl) (SPEC §10.2) and [`CloudOptions`]. Its
//! I/O runs on a private runtime that a thread of the store's own builds, drives and drops, so a caller never runs a
//! runtime and this crate's API names none, nor any type of the HTTP and object-store libraries under it. It is not an
//! embedded crate: no crate of the embedded stack depends on it yet (ROADMAP 12.1.13).
//!
//! A store finds its credentials and proxy as SPEC §10.3 says: from an [`Environment`] (by default a snapshot of the
//! process environment taken at open) with each provider's chain, unless [`Credentials`] and a [`Proxy`] are given.
//! No secret reaches a `Debug`, `Display`, error or `tracing` event of this crate (SPEC §10.1.2, Secrets).
//!
//! ```
//! use persia_cloud::{CloudOptions, CloudStorage, Credentials, Environment};
//! use persia_storage::{CloudUrl, Key, PutOutcome, Storage};
//!
//! // Opening makes no request: the first call makes one. These credentials are fake, and the environment is empty so
//! // nothing is read from this process's.
//! let url = CloudUrl::parse("s3://my-bucket/apps/search")?;
//! let options = CloudOptions::new()
//!     .region("eu-west-1")
//!     .credentials(Credentials::aws_keys("FAKE-AKID", "FAKE-SECRET"))
//!     .environment(Environment::empty());
//! let _store = CloudStorage::open(&url, options)?;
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

mod chain;
mod credentials;
mod credentials_file;
mod driver;
mod endpoint;
mod environment;
mod error_body;
mod errors;
mod http;
mod listing;
mod options;
mod percent;
mod proxy;
mod secret;
mod service;
mod store;

pub use credentials::Credentials;
pub use environment::Environment;
pub use options::CloudOptions;
pub use proxy::Proxy;
pub use store::{CloudStorage, OpenError};
