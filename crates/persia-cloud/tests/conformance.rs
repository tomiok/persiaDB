//! `CloudStorage` passes the `Storage` conformance suite of `persia-storage` (ROADMAP 2.2.3, 12.1.1; SPEC §10.1),
//! over an in-memory stand-in for the provider: every path of the crate but the HTTP requests. The suite is included
//! by path, which works inside the workspace (ADR-0078: where it lives once this crate is published is 12.1.13).
//! The real providers run it against their emulators in ROADMAP 12.2.4.

#![allow(clippy::unwrap_used)]

#[macro_use]
#[path = "../../persia-storage/tests/conformance/mod.rs"]
mod conformance;

use persia_cloud::{CloudOptions, CloudStorage};
use persia_storage::CloudUrl;

fn store(url: &str) -> CloudStorage {
    CloudStorage::in_memory(&CloudUrl::parse(url).unwrap(), CloudOptions::new()).unwrap()
}

/// Under a prefix, the common case: keys are objects under `<prefix>/`.
mod under_a_prefix {
    storage_conformance!(super::store("s3://bucket/apps/search"), cases = 64);
}

/// At the bucket's root (no prefix), on Azure's form.
mod at_the_root {
    storage_conformance!(super::store("az://account/container"), cases = 64);
}
