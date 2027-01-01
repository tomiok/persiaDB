//! `CloudStorage` against real servers (ROADMAP 12.2.4; SPEC §10.1.2, "What the emulators show"): MinIO, Azurite and
//! fake-gcs-server, the images of docker-compose.dev.yml. `scripts/emulators.sh` starts them, makes the bucket and the
//! objects these tests need, and runs this file with the feature `emulators`; without the feature it holds no test.
//!
//! Each server runs the conformance suite of `persia-storage`, and then what a script of answers cannot show: how the
//! server itself answers for a missing bucket, over a listing's real continuation tokens, and for the names of others.
//! Two tests pin a server's own defect, so that a bump of its image that mends it is seen here.
#![cfg(feature = "emulators")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
#![allow(clippy::doc_markdown)] // MinIO is a name, not code.

#[macro_use]
#[path = "../../persia-storage/tests/conformance/mod.rs"]
mod conformance;

mod common;
#[path = "emulators/failures.rs"]
mod failures;
#[path = "emulators/gcs_shim.rs"]
mod gcs_shim;
#[path = "emulators/late.rs"]
mod late;
#[path = "emulators/relay.rs"]
mod relay;
#[path = "emulators/writer.rs"]
mod writer;

use std::error::Error as StdError;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;

use common::Server;
use persia_cloud::{CloudOptions, CloudStorage, Credentials, Environment, Proxy};
use persia_storage::{CloudUrl, Error, ErrorKind, Key, KeyPrefix, Storage};

/// The bucket no script makes.
const NO_BUCKET: &str = "persia-no-such-bucket";

/// Azurite's published key: its documentation has it, and no real account does.
const AZURITE_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

/// The bucket scripts/emulators.sh made on each server.
fn bucket() -> String {
    std::env::var("PERSIA_EMULATOR_BUCKET").expect("run scripts/emulators.sh, which sets it")
}

fn open(url: &str, options: CloudOptions) -> CloudStorage {
    let options = options
        .environment(Environment::empty())
        .proxy(Proxy::none())
        .allow_http(true)
        .conditional_put(true)
        .compare_and_swap(true);
    CloudStorage::open(&CloudUrl::parse(url).unwrap(), options).unwrap()
}

/// A prefix no other store has: a store under it is empty.
fn fresh() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    format!("{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn minio_at(place: &str, password: &str) -> CloudStorage {
    let options = CloudOptions::new()
        .endpoint("http://127.0.0.1:9000")
        .credentials(Credentials::aws_keys("persia", password));
    open(&format!("s3://{place}"), options)
}

fn azurite_at(place: &str, key: &str) -> CloudStorage {
    let options = CloudOptions::new()
        .endpoint("http://127.0.0.1:10000/devstoreaccount1")
        .credentials(Credentials::azure_access_key(key));
    open(&format!("az://devstoreaccount1/{place}"), options)
}

/// fake-gcs-server asks for no credentials, and Persia sends it none.
fn gcs_on(endpoint: &str, place: &str) -> CloudStorage {
    let options = CloudOptions::new().endpoint(endpoint).skip_signature(true);
    open(&format!("gs://{place}"), options)
}

/// The test's own translation of an upload (`gcs_shim`), one for every test.
fn gcs_shim_endpoint() -> &'static str {
    static SHIM: LazyLock<Server> = LazyLock::new(gcs_shim::start);
    &SHIM.endpoint
}

/// Through `gcs_shim`.
fn gcs_at(place: &str) -> CloudStorage {
    gcs_on(gcs_shim_endpoint(), place)
}

/// A store on each server at `place`.
fn servers(place: &str) -> [(&'static str, CloudStorage); 3] {
    [
        ("MinIO", minio_at(place, "persia-dev-password")),
        ("Azurite", azurite_at(place, AZURITE_KEY)),
        ("fake-gcs-server", gcs_at(place)),
    ]
}

fn place() -> String {
    format!("{}/{}", bucket(), fresh())
}

mod on_minio {
    // On keys none of which is under another: see `minio_does_not_list_a_key_under_another`.
    storage_conformance!(
        super::minio_at(&super::place(), "persia-dev-password"),
        cases = 32,
        keys = crate::conformance::model_ops_of_one_depth()
    );
}

mod on_azurite {
    storage_conformance!(
        super::azurite_at(&super::place(), super::AZURITE_KEY),
        cases = 32
    );
}

mod on_fake_gcs_server {
    storage_conformance!(super::gcs_at(&super::place()), cases = 32);
}

fn key(text: &str) -> Key {
    Key::new(text).unwrap()
}

fn listed(store: &CloudStorage, prefix: &str) -> Vec<String> {
    let metas = store.list(&KeyPrefix::new(prefix).unwrap()).unwrap();
    metas
        .into_iter()
        .map(|meta| meta.key.as_str().to_owned())
        .collect()
}

fn cause(err: &Error) -> String {
    err.source().unwrap().to_string()
}

#[test]
fn a_missing_bucket_is_io_and_named_on_every_call() {
    // ROADMAP 12.1.6, on the servers that say so by a code: the bodies, the HEAD without one and Azurite's batch are
    // theirs, not a script's.
    for (name, store, bucket, code) in [
        (
            "MinIO",
            minio_at(NO_BUCKET, "persia-dev-password"),
            format!("the S3 bucket \"{NO_BUCKET}\""),
            "NoSuchBucket",
        ),
        (
            "Azurite",
            azurite_at(NO_BUCKET, AZURITE_KEY),
            format!("the Azure Blob Storage container \"devstoreaccount1/{NO_BUCKET}\""),
            "ContainerNotFound",
        ),
    ] {
        let k = key("manifests/1.mf");
        let calls: [(&str, Result<(), Error>); 7] = [
            ("get", store.get(&k).map(drop)),
            ("get_range", store.get_range(&k, 0..4).map(drop)),
            ("an empty range", store.get_range(&k, 3..3).map(drop)),
            ("put", store.put(&k, "m".into())),
            (
                "put_if_absent",
                store.put_if_absent(&k, "m".into()).map(drop),
            ),
            ("list", store.list(&KeyPrefix::new("").unwrap()).map(drop)),
            ("delete", store.delete(&k)),
        ];
        for (call, result) in calls {
            let err = result.unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Io, "{name}, {call}: {err:?}");
            assert_eq!(
                cause(&err),
                format!("{bucket} does not exist: HTTP 404 {code} [NotFound]"),
                "{name}, {call}"
            );
        }
    }
}

#[test]
fn a_missing_bucket_on_a_server_without_codes_fails_every_write_and_listing() {
    // fake-gcs-server says 404 without GCS's code, and 500 to a listing: a read and a delete cannot tell the bucket
    // from the object there (SPEC §10.1.2, "A missing bucket").
    let store = gcs_at(NO_BUCKET);
    let k = key("manifests/1.mf");
    for result in [
        store.put(&k, "m".into()),
        store.put_if_absent(&k, "m".into()).map(drop),
    ] {
        let err = result.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
        assert_eq!(
            cause(&err),
            format!("the GCS bucket \"{NO_BUCKET}\" may not exist: HTTP 404 [NotFound]")
        );
    }
    let err = store.list(&KeyPrefix::new("").unwrap()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Transient, "{err:?}");
    assert_eq!(store.get(&k).unwrap_err().kind(), ErrorKind::NotFound);
}

#[test]
fn refused_credentials_are_denied_with_the_servers_code() {
    // ROADMAP 12.1.7. A key of the right form, and not the server's.
    let wrong = "RkFLRS1LRVktRkFLRS1LRVktRkFLRS1LRVk=";
    for (name, store, code) in [
        (
            "MinIO",
            minio_at(&place(), "FAKE-PASSWORD"),
            "SignatureDoesNotMatch",
        ),
        (
            "Azurite",
            azurite_at(&place(), wrong),
            "AuthorizationFailure",
        ),
    ] {
        for err in [
            store.get(&key("k")).unwrap_err(),
            store.put(&key("k"), "x".into()).unwrap_err(),
            store.list(&KeyPrefix::new("").unwrap()).unwrap_err(),
        ] {
            assert_eq!(err.kind(), ErrorKind::Denied, "{name}: {err:?}");
            assert_eq!(
                cause(&err),
                format!("HTTP 403 {code} [PermissionDenied]"),
                "{name}"
            );
        }
    }
}

#[test]
fn keys_of_every_kind_of_character_are_listed_as_written() {
    let mut keys = [
        " lead",
        "a b",
        "a+b",
        "caf\u{e9}",
        "cafe\u{301}",
        "d/\u{65e5}\u{672c}",
        "dir / x",
        "per%cent",
        "per%25cent",
        "q?x=1&y=2",
        "quote\"'",
        "tag<b>&amp;",
        "trail ",
        "\u{1f980}",
        "~!@$^*()_=[]{};,.|#",
    ];
    keys.sort_unstable();
    for (name, store) in servers(&place()) {
        for k in keys {
            store.put(&key(k), k.to_owned().into()).unwrap();
        }
        assert_eq!(listed(&store, ""), keys, "{name}");
        for k in keys {
            assert_eq!(store.get(&key(k)).unwrap(), k, "{name}");
            store.delete(&key(k)).unwrap();
        }
        assert_eq!(listed(&store, ""), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn a_listing_of_more_than_one_page_has_every_key_once() {
    // One more than each server's page of its own: 1000 entries (S3, GCS), 5000 on Azure.
    thread::scope(|scope| {
        for (name, store) in servers(&place()) {
            let count: usize = if name == "Azurite" { 5001 } else { 1001 };
            scope.spawn(move || {
                let next = AtomicUsize::new(0);
                thread::scope(|scope| {
                    for _ in 0..16 {
                        scope.spawn(|| {
                            loop {
                                let n = next.fetch_add(1, Ordering::Relaxed);
                                if n >= count {
                                    return;
                                }
                                store.put(&key(&format!("p/{n:05}")), "x".into()).unwrap();
                            }
                        });
                    }
                });
                let expected: Vec<String> = (0..count).map(|n| format!("p/{n:05}")).collect();
                assert!(listed(&store, "p/") == expected, "{name}: {count} keys");
            });
        }
    });
}

#[test]
fn the_names_of_others_are_skipped() {
    // ROADMAP 12.1.18: the script put names that are no keys beside two that are, each server's own XML around them.
    for (name, store) in servers(&format!("{}/foreign", bucket())) {
        assert_eq!(listed(&store, ""), ["a/key", "key"], "{name}");
        assert_eq!(listed(&store, "a"), ["a/key"], "{name}");
    }
}

/// MinIO's own limit, not SPEC §10.1's: it keeps an object as a directory, so while `a` exists a listing does not go
/// into `a/`. No key of the remote layout (SPEC §10.4) is under another. When this fails, MinIO's image lists both:
/// run its suite on every key again.
#[test]
fn minio_does_not_list_a_key_under_another() {
    let store = minio_at(&place(), "persia-dev-password");
    store.put(&key("a"), "1".into()).unwrap();
    store.put(&key("a/b"), "2".into()).unwrap();
    assert_eq!(store.get(&key("a/b")).unwrap(), "2");
    assert_eq!(listed(&store, ""), ["a"]);
    store.delete(&key("a")).unwrap();
    assert_eq!(listed(&store, ""), ["a/b"]);
}

/// Why `gcs_shim` exists. When this fails, the image takes GCS's XML uploads: try the suite on it without the shim, and
/// whether it honours `x-goog-if-generation-match: 0`.
#[test]
fn fake_gcs_server_takes_no_xml_upload() {
    let store = gcs_on("http://localhost:4443", &place());
    let err = store.put(&key("k"), "x".into()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
    assert_eq!(cause(&err), "HTTP 400 [Generic]");
}
