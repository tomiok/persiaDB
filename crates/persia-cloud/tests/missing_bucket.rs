//! A bucket or container that does not exist (ROADMAP 12.1.6; SPEC §10.1.2, Errors), against a scripted server that
//! answers as each provider does. Invariants: such a bucket is an `Io` error that names it, never `NotFound`, an empty
//! listing or a delete's success, for every operation and provider; a missing object stays `NotFound`; the provider's
//! code is shown when Persia knows it, and nothing else of a response body ever is.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::error::Error as StdError;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::SystemTime;

mod common;

use common::{Reply, Request, Response, Server};
use persia_cloud::{CloudOptions, CloudStorage, Environment};
use persia_storage::retry::{ManualClock, RetryPolicy};
use persia_storage::{
    CloudUrl, Error, ErrorKind, Key, KeyPrefix, ObjectVersion, PutOutcome, Storage,
};

/// A provider: its URL, how an error names the store's bucket, and its two codes.
struct Provider {
    url: &'static str,
    bucket: &'static str,
    no_bucket: &'static str,
    no_object: &'static str,
}

const PROVIDERS: [Provider; 3] = [
    Provider {
        url: "s3://bucket/apps",
        bucket: "the S3 bucket \"bucket\"",
        no_bucket: "NoSuchBucket",
        no_object: "NoSuchKey",
    },
    Provider {
        url: "gs://bucket/apps",
        bucket: "the GCS bucket \"bucket\"",
        no_bucket: "NoSuchBucket",
        no_object: "NoSuchKey",
    },
    Provider {
        url: "az://acct/cont/apps",
        bucket: "the Azure Blob Storage container \"acct/cont\"",
        no_bucket: "ContainerNotFound",
        no_object: "BlobNotFound",
    },
];

/// What an error says of a code that is not on Persia's list.
const UNKNOWN: &str = " with a code Persia does not know";
/// Text a body holds and no error may show.
const LEAK: &str = "FAKE-REQUEST-ID";

fn error(status: u16, code: &str) -> Response {
    Response::new(status)
        .header("Content-Type", "application/xml")
        .body(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error>\n  <Code>{code}</Code>\n  <Message>It says {LEAK}.\n\
             RequestId:{LEAK}</Message>\n</Error>"
        ))
}

/// A 404 without a body, as every HEAD's is.
fn bare(status: u16) -> Response {
    let mut response = Response::new(status);
    response.head = true;
    response
}

/// Azure's Blob Batch answer to one delete: 202, with the delete's own answer inside.
fn batch(status: &str) -> Response {
    Response::new(202)
        .header("Content-Type", "multipart/mixed; boundary=batchresponse_1")
        .body(format!(
            "--batchresponse_1\r\nContent-Type: application/http\r\nContent-ID: 0\r\n\r\nHTTP/1.1 {status}\r\n\
             x-ms-request-id: {LEAK}\r\n\r\n\r\n--batchresponse_1--"
        ))
}

fn open(server: &Server, url: &str) -> CloudStorage {
    let options = CloudOptions::new()
        .environment(Environment::empty())
        .endpoint(server.endpoint.clone())
        .allow_http(true)
        .skip_signature(true)
        .conditional_put(true)
        .compare_and_swap(true)
        .retry(RetryPolicy::default())
        .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
        .jitter_seed(7);
    CloudStorage::open(&CloudUrl::parse(url).unwrap(), options).unwrap()
}

/// A server that answers its `n`th request with the `n`th response, and any more with a 500 the test does not expect.
fn scripted(url: &str, script: Vec<Response>) -> (Server, CloudStorage) {
    let server = Server::start(move |request: &Request| {
        Reply::Respond(
            script
                .get(request.seq)
                .cloned()
                .unwrap_or_else(|| Response::new(500)),
        )
    });
    let store = open(&server, url);
    (server, store)
}

fn key() -> Key {
    Key::new("manifests/1.mf").unwrap()
}

/// The error's text and its causes', in both forms.
fn chain(err: &Error) -> String {
    let mut text = String::new();
    let mut next: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(err) = next {
        write!(text, "{err} | {err:?} | ").unwrap();
        next = err.source();
    }
    text
}

fn cause(err: &Error) -> String {
    err.source().unwrap().to_string()
}

type Call = (&'static str, fn(&CloudStorage) -> Result<(), Error>);

/// Every call that makes a request, the empty range (which asks the object's size) apart.
const CALLS: [Call; 8] = [
    ("get", |s| s.get(&key()).map(drop)),
    ("get_range", |s| s.get_range(&key(), 0..4).map(drop)),
    ("put", |s| s.put(&key(), "m".into())),
    ("put_if_absent", |s| {
        s.put_if_absent(&key(), "m".into()).map(drop)
    }),
    ("list", |s| {
        s.list(&KeyPrefix::new("manifests/").unwrap()).map(drop)
    }),
    ("delete", |s| s.delete(&key())),
    ("get_versioned", |s| s.get_versioned(&key()).map(drop)),
    ("put_if_version", |s| {
        s.put_if_version(&key(), "m".into(), &ObjectVersion::new("7"))
            .map(drop)
    }),
];

#[test]
fn a_missing_bucket_is_io_and_named_for_every_call_and_provider() {
    for (i, provider) in PROVIDERS.iter().enumerate() {
        for (name, call) in CALLS {
            let (server, store) = scripted(provider.url, vec![error(404, provider.no_bucket); 5]);
            let err = call(&store).unwrap_err();
            let at = format!("{name} on {}", provider.url);
            assert_eq!(err.kind(), ErrorKind::Io, "{at}: {err:?}");
            assert_eq!(
                cause(&err),
                format!(
                    "{} does not exist: HTTP 404 {} [{}]",
                    provider.bucket,
                    provider.no_bucket,
                    // The library has no class of its own for a whole batch refused.
                    if (name, i) == ("delete", 2) {
                        "Generic"
                    } else {
                        "NotFound"
                    }
                ),
                "{at}"
            );
            assert!(!chain(&err).contains(LEAK), "{at}: {}", chain(&err));
            // Not retried, and nothing more is asked about an object of a bucket that is not there. S3's library gives
            // a 404 to a conditional update as a failed condition, so its read-back finds out.
            let requests = if (name, i) == ("put_if_version", 0) {
                2
            } else {
                1
            };
            assert_eq!(server.seen().len(), requests, "{at}: {:?}", server.seen());
        }
    }
}

#[test]
fn an_empty_range_in_a_missing_bucket_asks_a_read_for_the_code() {
    // The object's size is a HEAD's answer, and a HEAD's 404 has no body.
    for provider in &PROVIDERS {
        let (server, store) = scripted(
            provider.url,
            vec![bare(404), error(404, provider.no_bucket)],
        );
        let err = store.get_range(&key(), 3..3).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Io, "{}: {err:?}", provider.url);
        assert!(cause(&err).contains(provider.bucket), "{}", cause(&err));
        let methods: Vec<String> = server.seen().into_iter().map(|s| s.method).collect();
        assert_eq!(methods, ["HEAD", "GET"], "{}", provider.url);

        let (server, store) = scripted(
            provider.url,
            vec![bare(404), error(404, provider.no_object)],
        );
        let err = store.get_range(&key(), 3..3).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound, "{}: {err:?}", provider.url);
        assert_eq!(server.seen().len(), 2, "{}", provider.url);
    }
}

#[test]
fn the_read_that_asks_for_the_code_can_find_the_object_or_fail_itself() {
    // The object appeared between the two requests: it was not there when the call asked.
    for found in [
        Response::new(206)
            .header("Content-Range", "bytes 0-0/9")
            .body("x"),
        Response::new(416),
    ] {
        let (server, store) = scripted("s3://bucket/apps", vec![bare(404), found]);
        let err = store.get_range(&key(), 3..3).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound, "{err:?}");
        assert_eq!(server.seen().len(), 2);
    }
    // It failed for a while: which of the two is missing is not known, so the call is retried from its HEAD.
    let (server, store) = scripted(
        "s3://bucket/apps",
        vec![bare(404), error(503, "SlowDown"), Response::head(9)],
    );
    assert!(store.get_range(&key(), 3..3).unwrap().is_empty());
    assert_eq!(server.seen().len(), 3);
    // It was refused.
    let (_server, store) = scripted(
        "s3://bucket/apps",
        vec![bare(404), error(403, "AccessDenied")],
    );
    let err = store.get_range(&key(), 3..3).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Denied, "{err:?}");
    assert_eq!(cause(&err), "HTTP 403 AccessDenied [PermissionDenied]");
}

#[test]
fn a_missing_object_stays_not_found_and_its_delete_succeeds() {
    for provider in &PROVIDERS {
        // With the provider's code, without a body, and with a body that is not the provider's.
        for reply in [
            error(404, provider.no_object),
            bare(404),
            Response::new(404).body("Not Found\n"),
        ] {
            let (server, store) = scripted(provider.url, vec![reply.clone(); 3]);
            for read in [
                store.get(&key()).map(drop),
                store.get_range(&key(), 0..4).map(drop),
            ] {
                let err = read.unwrap_err();
                assert_eq!(err.kind(), ErrorKind::NotFound, "{}: {err:?}", provider.url);
            }
            assert_eq!(server.seen().len(), 2, "{}", provider.url);
        }
    }
    for provider in &PROVIDERS[..2] {
        let (server, store) = scripted(provider.url, vec![error(404, provider.no_object)]);
        store.delete(&key()).unwrap();
        assert_eq!(server.seen().len(), 1, "{}", provider.url);
    }
}

#[test]
fn an_azure_delete_asks_a_read_only_when_the_blob_is_not_there() {
    let url = "az://acct/cont/apps";
    let (server, store) = scripted(url, vec![batch("202 Accepted")]);
    store.delete(&key()).unwrap();
    assert_eq!(server.seen().len(), 1, "a blob that was there");

    let (server, store) = scripted(
        url,
        vec![
            batch("404 The specified blob does not exist."),
            error(404, "BlobNotFound"),
        ],
    );
    store.delete(&key()).unwrap();
    let methods: Vec<String> = server.seen().into_iter().map(|s| s.method).collect();
    assert_eq!(methods, ["POST", "GET"]);

    // Azurite's answer for a missing container: the batch succeeds, and the delete inside it is a 404.
    let (server, store) = scripted(
        url,
        vec![
            batch("404 The specified container does not exist."),
            error(404, "ContainerNotFound"),
        ],
    );
    let err = store.delete(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
    assert!(cause(&err).contains("container \"acct/cont\" does not exist"));
    assert_eq!(server.seen().len(), 2);

    // Written again between the two requests: it was deleted.
    let (_server, store) = scripted(
        url,
        vec![
            batch("404 The specified blob does not exist."),
            Response::new(206)
                .header("Content-Range", "bytes 0-0/9")
                .body("x"),
        ],
    );
    store.delete(&key()).unwrap();
}

#[test]
fn a_404_without_a_code_to_a_write_or_a_listing_is_about_the_bucket() {
    // An endpoint that is not a provider's may answer without a code: a write needs no object, and a listing of
    // nothing is empty, so what is missing is the bucket. Never `NotFound`, which `put_if_absent` would not return.
    for provider in &PROVIDERS {
        for (name, call) in [CALLS[2], CALLS[3], CALLS[4]] {
            for (reply, code) in [
                (bare(404), ""),
                (Response::new(404).body("Not Found\n"), ""),
                (error(404, "SomethingNew"), UNKNOWN),
            ] {
                let (server, store) = scripted(provider.url, vec![reply; 5]);
                let err = call(&store).unwrap_err();
                let at = format!("{name} on {}", provider.url);
                assert_eq!(err.kind(), ErrorKind::Io, "{at}: {err:?}");
                assert_eq!(
                    cause(&err),
                    format!(
                        "{} may not exist: HTTP 404{code} [NotFound]",
                        provider.bucket
                    ),
                    "{at}"
                );
                assert_eq!(server.seen().len(), 1, "{at}");
            }
        }
    }
}

#[test]
fn a_404_about_something_else_is_io_with_its_code() {
    // Azure answers a request without credentials to a private container with a 404 `ResourceNotFound`.
    for (name, call) in CALLS {
        let (_server, store) = scripted(
            "az://acct/cont/apps",
            vec![error(404, "ResourceNotFound"); 2],
        );
        let err = call(&store).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Io, "{name}: {err:?}");
        // The library has no class of its own for a whole batch refused.
        let class = if name == "delete" {
            "Generic"
        } else {
            "NotFound"
        };
        assert_eq!(
            cause(&err),
            format!("HTTP 404 ResourceNotFound [{class}]"),
            "{name}"
        );
    }
    // A write answered with the code of a missing object: not a missing bucket, and not `NotFound` either.
    let (_server, store) = scripted("s3://bucket/apps", vec![error(404, "NoSuchKey")]);
    let err = store.put(&key(), "m".into()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
    assert_eq!(cause(&err), "HTTP 404 NoSuchKey [NotFound]");
}

#[test]
fn a_404_with_a_code_persia_does_not_know_is_no_missing_object() {
    // The server gave a reason, such as S3's `NoSuchAccessPoint`. `NotFound` would make the delete succeed and the
    // read say there is no database.
    for (i, provider) in PROVIDERS.iter().enumerate() {
        for (name, call) in [CALLS[0], CALLS[1], CALLS[5]] {
            // A ranged read that fails asks for the object's size too (a HEAD, then a read for its code), and that
            // says no more.
            let unknown = || error(404, "SomethingNew");
            let script = if name == "get_range" {
                vec![unknown(), bare(404), unknown()]
            } else {
                vec![unknown()]
            };
            let requests = script.len();
            let (server, store) = scripted(provider.url, script);
            let err = call(&store).unwrap_err();
            let at = format!("{name} on {}", provider.url);
            assert_eq!(err.kind(), ErrorKind::Io, "{at}: {err:?}");
            let class = if (name, i) == ("delete", 2) {
                "Generic"
            } else {
                "NotFound"
            };
            assert_eq!(cause(&err), format!("HTTP 404{UNKNOWN} [{class}]"), "{at}");
            assert!(!chain(&err).contains("SomethingNew"), "{at}");
            assert_eq!(server.seen().len(), requests, "{at}: {:?}", server.seen());
        }
    }
    // The same from the read that asks for the code after an Azure batch's 404.
    let (_server, store) = scripted(
        "az://acct/cont/apps",
        vec![batch("404 Not here."), error(404, "SomethingNew")],
    );
    let err = store.delete(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
}

#[test]
fn a_refusal_is_denied_for_every_call_and_provider() {
    for provider in &PROVIDERS {
        for (name, call) in CALLS {
            for (status, code) in [
                (403, "AccessDenied"),
                (401, "NoAuthenticationInformation"),
                (403, "SomethingNew"),
            ] {
                let (server, store) = scripted(provider.url, vec![error(status, code); 5]);
                let err = call(&store).unwrap_err();
                let at = format!("{name} on {}: {status}", provider.url);
                assert_eq!(err.kind(), ErrorKind::Denied, "{at}: {err:?}");
                assert!(!chain(&err).contains(LEAK), "{at}: {}", chain(&err));
                assert_eq!(server.seen().len(), 1, "{at}: not retried");
            }
        }
    }
}

#[test]
fn a_bucket_that_goes_missing_during_a_conditional_create_ends_it() {
    // The create found an object, and by the read-back the bucket is gone: not a lost race to repeat.
    let (server, store) = scripted(
        "s3://bucket/apps",
        vec![error(412, "PreconditionFailed"), error(404, "NoSuchBucket")],
    );
    let err = store.put_if_absent(&key(), "m".into()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
    assert!(cause(&err).contains("the S3 bucket \"bucket\" does not exist"));
    assert_eq!(server.seen().len(), 2);

    // Nor is a reason Persia does not know: it is no missing object.
    let (server, store) = scripted(
        "s3://bucket/apps",
        vec![error(412, "PreconditionFailed"), error(404, "SomethingNew")],
    );
    let err = store.put_if_absent(&key(), "m".into()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
    assert_eq!(server.seen().len(), 2);

    // An object that is gone is: the create runs again.
    let (server, store) = scripted(
        "s3://bucket/apps",
        vec![
            error(409, "ConditionalRequestConflict"),
            error(404, "NoSuchKey"),
            Response::new(200),
        ],
    );
    assert_eq!(
        store.put_if_absent(&key(), "m".into()).unwrap(),
        PutOutcome::Created
    );
    assert_eq!(server.seen().len(), 3);
}

#[test]
fn every_error_with_a_response_shows_a_known_code_and_nothing_else_of_the_body() {
    for (status, code, class) in [
        (403, "SignatureDoesNotMatch", "PermissionDenied"),
        (401, "NoAuthenticationInformation", "Unauthenticated"),
        (400, "InvalidRequest", "Generic"),
    ] {
        let (_server, store) = scripted("s3://bucket/apps", vec![error(status, code)]);
        let err = store.get(&key()).unwrap_err();
        assert_eq!(cause(&err), format!("HTTP {status} {code} [{class}]"));
        assert!(!chain(&err).contains(LEAK), "{}", chain(&err));

        let (_server, store) = scripted("s3://bucket/apps", vec![error(status, LEAK)]);
        let err = store.get(&key()).unwrap_err();
        assert_eq!(cause(&err), format!("HTTP {status}{UNKNOWN} [{class}]"));
        assert!(!chain(&err).contains(LEAK), "{}", chain(&err));
    }
}
