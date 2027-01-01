//! Listings of a bucket Persia shares with others (ROADMAP 12.1.18; SPEC §10.1, §10.1.2, Objects), against a scripted
//! server that writes each provider's XML. Invariants: a name that is no key is skipped, whatever it is, and never
//! fails, hides or repeats a key's; no name makes a listing go round for ever; a page cut off or not XML is still an error.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

mod common;

use common::{Reply, Request, Response, Server, bounded};
use persia_cloud::{CloudOptions, CloudStorage, Environment};
use persia_storage::retry::{ManualClock, RetryPolicy};
use persia_storage::{CloudUrl, ErrorKind, KeyPrefix, Result, Storage};

/// The names an object store takes and a key is not, relative to the directory they are in.
const FOREIGN: [&str; 14] = [
    "folder/",
    "/lead",
    "//",
    "a//b",
    "deep/a//b",
    "a/./b",
    "a/../b",
    "./x",
    "..",
    "ctl\u{1}",
    "dir\u{1f}/x",
    "nl\nx",
    "back\\slash",
    "c:/x",
];

/// Names that are keys, some next to a foreign one.
const KEYS: [&str; 13] = [
    " before",
    "a",
    "a/b",
    "a/x&y <z>",
    "after ",
    "dir / x",
    "deep/a/b",
    "folder",
    "folder/x",
    "plus+100%",
    "sp ace/né",
    "z",
    "\u{fffe}",
];

/// `name` as XML text: what XML cannot hold is a reference.
fn xml(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            c if c.is_control() => format!("&#x{:x};", u32::from(c)),
            c => c.to_string(),
        })
        .collect()
}

/// Answers a listing with a delimiter over `names`, `per_page` entries a page, in the provider's XML.
fn list(names: &[String], per_page: usize, request: &Request) -> Response {
    let azure = request.query_value("comp").as_deref() == Some("list");
    if !azure && request.query_value("list-type").as_deref() != Some("2") {
        return Response::new(500);
    }
    let prefix = request.query_value("prefix").unwrap_or_default();
    assert_eq!(request.query_value("delimiter").as_deref(), Some("/"));
    let mut entries: Vec<(String, bool)> = names
        .iter()
        .filter_map(|name| {
            let rest = name.strip_prefix(&prefix)?;
            Some(match rest.find('/') {
                Some(at) => (format!("{prefix}{}", rest.get(..=at).unwrap()), true),
                None => (name.clone(), false),
            })
        })
        .collect();
    entries.sort();
    entries.dedup();
    let token = if azure {
        "marker"
    } else {
        "continuation-token"
    };
    let from: usize = request
        .query_value(token)
        .map_or(0, |token| token.parse().unwrap());
    let page = &entries[from..entries.len().min(from + per_page)];
    let next = (from + per_page < entries.len()).then(|| (from + per_page).to_string());
    let mut body = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    if azure {
        write!(
            body,
            "<EnumerationResults><Prefix>{}</Prefix><Blobs>",
            xml(&prefix)
        )
        .unwrap();
        for (name, is_prefix) in page {
            // Azure's rule: a name XML cannot hold is percent-encoded, and says so.
            let element = if name.chars().any(|c| c.is_control() || c == '\u{fffe}') {
                let mut encoded = String::new();
                for byte in name.bytes() {
                    match byte {
                        b'a'..=b'z' | b'/' => encoded.push(char::from(byte)),
                        byte => write!(encoded, "%{byte:02X}").unwrap(),
                    }
                }
                format!("<Name Encoded=\"true\">{encoded}</Name>")
            } else {
                format!("<Name>{}</Name>", xml(name))
            };
            if *is_prefix {
                write!(body, "<BlobPrefix>{element}</BlobPrefix>").unwrap();
            } else {
                write!(
                    body,
                    "<Blob>{element}<Properties><Last-Modified>Wed, 23 Dec 2026 10:00:00 GMT</Last-Modified>\
                     <Etag>0x1</Etag><Content-Length>1</Content-Length><Content-Type>text/plain</Content-Type>\
                     </Properties></Blob>"
                )
                .unwrap();
            }
        }
        write!(
            body,
            "</Blobs><NextMarker>{}</NextMarker></EnumerationResults>",
            next.unwrap_or_default()
        )
        .unwrap();
    } else {
        write!(body, "<ListBucketResult><Prefix>{}</Prefix>", xml(&prefix)).unwrap();
        for (name, is_prefix) in page {
            let name = xml(name);
            if *is_prefix {
                write!(
                    body,
                    "<CommonPrefixes><Prefix>{name}</Prefix></CommonPrefixes>"
                )
                .unwrap();
            } else {
                write!(
                    body,
                    "<Contents><Key>{name}</Key><LastModified>2026-12-23T10:00:00.000Z</LastModified>\
                     <ETag>\"e1\"</ETag><Size>1</Size></Contents>"
                )
                .unwrap();
            }
        }
        if let Some(next) = next {
            write!(
                body,
                "<NextContinuationToken>{next}</NextContinuationToken>"
            )
            .unwrap();
        }
        body.push_str("</ListBucketResult>");
    }
    Response::new(200)
        .header("Content-Type", "application/xml")
        .body(body)
}

fn open(server: &Server, url: &str) -> CloudStorage {
    let options = CloudOptions::new()
        .environment(Environment::empty())
        .endpoint(server.endpoint.clone())
        .allow_http(true)
        .skip_signature(true)
        .retry(RetryPolicy::default())
        .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
        .jitter_seed(7);
    CloudStorage::open(&CloudUrl::parse(url).unwrap(), options).unwrap()
}

/// The keys of a listing, within 20 s: a listing that does not end fails the test instead of hanging it.
fn keys(store: CloudStorage, prefix: &str) -> (CloudStorage, Result<Vec<String>>) {
    let prefix = KeyPrefix::new(prefix).unwrap();
    bounded("a listing", Duration::from_secs(20), move || {
        let listed = store.list(&prefix).map(|metas| {
            metas
                .into_iter()
                .map(|meta| meta.key.as_str().to_owned())
                .collect()
        });
        (store, listed)
    })
}

const URLS: [&str; 6] = [
    "s3://bucket/apps",
    "gs://bucket/apps",
    "az://acct/cont/apps",
    "s3://bucket",
    "gs://bucket",
    "az://acct/cont",
];

#[test]
fn foreign_names_are_skipped_and_every_key_is_listed_once() {
    for url in URLS {
        let dir = if url.ends_with("/apps") { "apps/" } else { "" };
        let names: Vec<String> = FOREIGN
            .iter()
            .chain(&KEYS)
            .map(|name| format!("{dir}{name}"))
            .collect();
        for per_page in [1, 3, 1000] {
            let names = names.clone();
            let server =
                Server::start(move |request| Reply::Respond(list(&names, per_page, request)));
            let mut store = open(&server, url);
            for prefix in ["", "a", "a/", "deep/", "folder", "folder/", "nothing/"] {
                let (back, listed) = keys(store, prefix);
                store = back;
                let mut expected: Vec<&str> = KEYS
                    .into_iter()
                    .filter(|key| key.starts_with(prefix))
                    .collect();
                expected.sort_unstable();
                assert_eq!(
                    listed.unwrap(),
                    expected,
                    "{url}, {prefix:?}, {per_page} a page"
                );
            }
        }
    }
}

#[test]
fn a_bucket_of_foreign_names_only_lists_as_empty() {
    for url in &URLS[..3] {
        let names: Vec<String> = FOREIGN.iter().map(|name| format!("apps/{name}")).collect();
        let server = Server::start(move |request| Reply::Respond(list(&names, 2, request)));
        let (_store, listed) = keys(open(&server, url), "");
        assert_eq!(listed.unwrap(), Vec::<String>::new(), "{url}");
    }
}

#[test]
fn an_object_whose_name_starts_with_a_slash_does_not_send_the_listing_round() {
    // At a bucket's root it is under the common prefix `/`, which the library reads as the root again.
    let names = ["/x".to_owned(), "k".to_owned()];
    let server = Server::start(move |request| Reply::Respond(list(&names, 10, request)));
    let (_store, listed) = keys(open(&server, "s3://bucket"), "");
    assert_eq!(listed.unwrap(), ["k"]);
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_listing_that_names_its_own_directory_again_ends() {
    // No provider writes one; a server that did would send the descent round for ever.
    let names = "<ListBucketResult><CommonPrefixes><Prefix>apps/</Prefix></CommonPrefixes></ListBucketResult>";
    let server = Server::start(move |_| Reply::Respond(Response::new(200).body(names)));
    let (_store, listed) = keys(open(&server, "s3://bucket/apps"), "");
    assert_eq!(listed.unwrap(), Vec::<String>::new());
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_page_that_is_cut_off_is_transient_and_one_that_is_not_xml_is_io() {
    let server = Server::start(|request| {
        if request.seq == 0 {
            // More announced than sent, a foreign name in what was.
            let page = "<ListBucketResult><Contents><Key>apps/a//b</Key><Size>1</Size></Contents></ListBucketResult>";
            Reply::CutOff(Response::new(200).body(page), 40)
        } else {
            Reply::Respond(list(&["apps/k".to_owned()], 10, request))
        }
    });
    let (_store, listed) = keys(open(&server, "s3://bucket/apps"), "");
    assert_eq!(listed.unwrap(), ["k"], "retried");
    assert_eq!(server.seen().len(), 2);

    for body in [
        "<ListBucketResult><Contents><Key>apps/a//b</Key>",
        "not XML",
        "",
    ] {
        let server = Server::start(move |_| Reply::Respond(Response::new(200).body(body)));
        let (_store, listed) = keys(open(&server, "s3://bucket/apps"), "");
        assert_eq!(listed.unwrap_err().kind(), ErrorKind::Io, "{body:?}");
    }
}
