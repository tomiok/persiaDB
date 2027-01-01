//! `CloudStorage` over the real S3 path (`object_store`'s S3 client, Persia's HTTP client, the I/O thread) against a
//! scripted HTTP server on localhost (ROADMAP 12.1.1; SPEC §10.1.2): the status codes the store maps, the retries it
//! makes (only its own policy's), and the conditional create with its read-back. No emulator (that is ROADMAP 12.2.4),
//! no TLS (12.1.10), no runtime in the test: the server is a std thread.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

mod common;

use bytes::Bytes;
use persia_cloud::{CloudOptions, CloudStorage, Environment, Proxy};
use persia_storage::retry::{Clock, ManualClock, RetryPolicy};
use persia_storage::{CloudUrl, Error, ErrorKind, Key, ObjectVersion, Op, PutOutcome, Storage};

/// A request as the server read it.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Answers each connection's one request with the next scripted response, and records the requests.
struct Server {
    endpoint: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

fn response(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nETag: \"e1\"\r\nLast-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A response with extra header lines (each ending in `\r\n`) and a body.
fn response_with(status: u16, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nETag: \"e1\"\r\nLast-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\n\
         {headers}Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// The answer to a HEAD of an object of `size` bytes: its length, and no body.
fn head(size: usize) -> String {
    format!(
        "HTTP/1.1 200 X\r\nContent-Length: {size}\r\nETag: \"e1\"\r\nLast-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\n\
         Connection: close\r\n\r\n"
    )
}

impl Server {
    fn start(script: Vec<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        thread::spawn(move || {
            for reply in script {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let request = read_request(&stream);
                log.lock().unwrap().push(request);
                let mut stream = stream;
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        Self { endpoint, seen }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn store(&self, options: CloudOptions) -> CloudStorage {
        self.store_at("s3://bucket/apps", options)
    }

    fn store_at(&self, url: &str, options: CloudOptions) -> CloudStorage {
        let url = CloudUrl::parse(url).unwrap();
        let options = options
            .environment(Environment::empty())
            .endpoint(self.endpoint.clone())
            .allow_http(true)
            .skip_signature(true)
            .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
            .jitter_seed(7);
        CloudStorage::open(&url, options).unwrap()
    }
}

fn read_request(stream: &TcpStream) -> Seen {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }
    let seen = Seen {
        method,
        path,
        headers,
    };
    let length: usize = seen
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    seen
}

fn key() -> Key {
    Key::new("manifests/00000000000000000001.mf").unwrap()
}

#[test]
fn a_get_goes_to_the_object_under_the_prefix() {
    let server = Server::start(vec![response(200, "hello")]);
    let store = server.store(CloudOptions::new());
    assert_eq!(store.get(&key()).unwrap(), Bytes::from_static(b"hello"));
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "GET");
    // An overridden endpoint is addressed path-style: /<bucket>/<prefix>/<key>.
    assert_eq!(
        seen[0].path,
        "/bucket/apps/manifests/00000000000000000001.mf"
    );
    assert!(
        seen[0]
            .header("user-agent")
            .is_some_and(|ua| ua.starts_with("persia-cloud/")),
        "{seen:?}"
    );
}

#[test]
fn a_5xx_is_retried_by_the_store_policy() {
    let server = Server::start(vec![
        response(503, ""),
        response(500, ""),
        response(200, "ok"),
    ]);
    let store = server.store(CloudOptions::new());
    assert_eq!(store.get(&key()).unwrap(), Bytes::from_static(b"ok"));
    assert_eq!(server.seen().len(), 3);
}

#[test]
fn nothing_below_the_store_retries() {
    // One attempt allowed: exactly one request, whatever object_store or reqwest would have done on a 503.
    let server = Server::start(vec![response(503, ""), response(200, "late")]);
    let store = server.store(CloudOptions::new().retry(RetryPolicy::NONE));
    let err = store.get(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Transient, "{err}");
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_429_is_transient() {
    let server = Server::start(vec![response(429, "")]);
    let store = server.store(CloudOptions::new().retry(RetryPolicy::NONE));
    assert_eq!(store.get(&key()).unwrap_err().kind(), ErrorKind::Transient);
}

#[test]
fn a_404_is_not_found_and_not_retried() {
    let server = Server::start(vec![response(404, ""), response(200, "never")]);
    let store = server.store(CloudOptions::new());
    let err = store.get(&key()).unwrap_err();
    assert!(
        matches!(&err, Error::NotFound { key: k } if *k == key()),
        "{err}"
    );
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_401_and_a_403_are_denied_and_not_retried() {
    for status in [401, 403] {
        let server = Server::start(vec![response(status, ""), response(200, "never")]);
        let store = server.store(CloudOptions::new());
        let err = store.get(&key()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Denied, "{status}: {err:?}");
        assert_eq!(server.seen().len(), 1, "{status}");
    }
}

#[test]
fn a_400_is_io_and_not_retried() {
    let server = Server::start(vec![response(400, ""), response(200, "never")]);
    let store = server.store(CloudOptions::new());
    assert_eq!(store.get(&key()).unwrap_err().kind(), ErrorKind::Io);
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_refused_connection_is_transient() {
    let url = CloudUrl::parse("s3://bucket").unwrap();
    let options = CloudOptions::new()
        .environment(Environment::empty())
        .endpoint(common::REFUSED_ENDPOINT)
        .allow_http(true)
        .skip_signature(true)
        .retry(RetryPolicy::NONE);
    let store = CloudStorage::open(&url, options).unwrap();
    assert_eq!(store.get(&key()).unwrap_err().kind(), ErrorKind::Transient);
}

#[test]
fn an_http_endpoint_is_refused_unless_allowed() {
    let server = Server::start(vec![response(200, "never")]);
    let url = CloudUrl::parse("s3://bucket").unwrap();
    let options = CloudOptions::new()
        .environment(Environment::empty())
        .endpoint(server.endpoint.clone())
        .skip_signature(true)
        .retry(RetryPolicy::NONE);
    let err = CloudStorage::open(&url, options)
        .unwrap()
        .get(&key())
        .unwrap_err();
    // A setting, not a failure that may pass: `Io`, never retried.
    assert_eq!(err.kind(), ErrorKind::Io, "{err}");
    assert!(server.seen().is_empty());
}

#[test]
fn the_conditional_create_sends_if_none_match_and_resolves_a_conflict() {
    // 412: the object exists. The read-back finds this writer's bytes (an earlier attempt applied): Created.
    let server = Server::start(vec![response(412, ""), response(200, "m1")]);
    let store = server.store(CloudOptions::new().conditional_put(true));
    assert_eq!(
        store.put_if_absent(&key(), "m1".into()).unwrap(),
        PutOutcome::Created
    );
    let seen = server.seen();
    assert_eq!(seen[0].method, "PUT");
    assert_eq!(seen[0].header("if-none-match"), Some("*"));
    assert_eq!(seen[1].method, "GET");

    // Another writer's bytes: AlreadyExists.
    let server = Server::start(vec![response(412, ""), response(200, "other")]);
    let store = server.store(CloudOptions::new().conditional_put(true));
    assert_eq!(
        store.put_if_absent(&key(), "m1".into()).unwrap(),
        PutOutcome::AlreadyExists
    );
}

#[test]
fn a_conflict_whose_object_is_not_there_is_retried() {
    // 409 ConditionalRequestConflict, and the read-back finds nothing: repeated, then created.
    let server = Server::start(vec![
        response(409, ""),
        response(404, ""),
        response(200, ""),
    ]);
    let store = server.store(CloudOptions::new().conditional_put(true));
    assert_eq!(
        store.put_if_absent(&key(), "m1".into()).unwrap(),
        PutOutcome::Created
    );
    let methods: Vec<String> = server.seen().into_iter().map(|s| s.method).collect();
    assert_eq!(methods, ["PUT", "GET", "PUT"]);
}

#[test]
fn an_overridden_endpoint_claims_no_conditional_put_by_default() {
    let server = Server::start(vec![response(200, "never")]);
    let store = server.store(CloudOptions::new());
    assert!(!store.capabilities().conditional_put);
    let err = store.put_if_absent(&key(), "m1".into()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unsupported);
    assert!(
        server.seen().is_empty(),
        "no request without the capability"
    );
}

#[test]
fn a_put_sends_the_bytes_and_a_409_on_it_is_transient() {
    let server = Server::start(vec![response(409, ""), response(200, "")]);
    let store = server.store(CloudOptions::new());
    store.put(&key(), "m1".into()).unwrap();
    let seen = server.seen();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|s| s.method == "PUT"));
    assert_eq!(seen[1].header("content-length"), Some("2"));
    assert_eq!(seen[0].header("if-none-match"), None);
}

#[test]
fn a_store_drops_promptly_after_use() {
    let server = Server::start(vec![response(200, "x")]);
    let store = server.store(CloudOptions::new());
    assert_eq!(store.get(&key()).unwrap(), "x");
    let start = std::time::Instant::now();
    drop(store);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn an_s3_delete_is_one_delete_request() {
    // S3 answers a DELETE with 204 whether the key exists or not. One DELETE per key, never the bulk
    // `POST /?delete`, whose 200 body can carry a per-key failure the store would not retry.
    let server = Server::start(vec![response(204, ""), response(500, "never")]);
    let store = server.store(CloudOptions::new());
    store.delete(&key()).unwrap();
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "DELETE");
    assert_eq!(
        seen[0].path,
        "/bucket/apps/manifests/00000000000000000001.mf"
    );
}

#[test]
fn a_gcs_delete_answered_by_404_is_done_and_not_retried() {
    // GCS answers a missing object's DELETE with 404: SPEC §10.1 makes it a success.
    let server = Server::start(vec![response(404, ""), response(500, "never")]);
    let store = server.store_at("gs://bucket/apps", CloudOptions::new());
    store.delete(&key()).unwrap();
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "DELETE");
}

#[test]
fn a_ranged_get_sends_the_range_and_returns_its_bytes() {
    let server = Server::start(vec![response_with(
        206,
        "Content-Range: bytes 1-3/5\r\n",
        "ell",
    )]);
    let store = server.store(CloudOptions::new());
    assert_eq!(&*store.get_range(&key(), 1..4).unwrap(), b"ell");
    assert_eq!(server.seen()[0].header("range"), Some("bytes=1-3"));
}

#[test]
fn a_range_running_past_the_end_is_a_short_read() {
    // The provider returns the bytes the object has from the start (206 with a shorter range); the size says why.
    let server = Server::start(vec![
        response_with(206, "Content-Range: bytes 2-4/5\r\n", "llo"),
        head(5),
    ]);
    let store = server.store(CloudOptions::new());
    let err = store.get_range(&key(), 2..8).unwrap_err();
    assert!(
        matches!(&err, Error::ShortRead { returned: 3, .. }),
        "{err:?}"
    );
}

#[test]
fn a_range_starting_past_the_end_is_a_short_read() {
    // 416 Range Not Satisfiable, then the size: nothing from the start on.
    let server = Server::start(vec![response(416, ""), head(5)]);
    let store = server.store(CloudOptions::new().retry(RetryPolicy::NONE));
    let err = store.get_range(&key(), 7..9).unwrap_err();
    assert!(
        matches!(&err, Error::ShortRead { returned: 0, .. }),
        "{err:?}"
    );
}

#[test]
fn a_body_cut_off_is_transient() {
    // Ten bytes announced, five sent, then the connection closes.
    let cut = "HTTP/1.1 200 X\r\nContent-Length: 10\r\nETag: \"e1\"\r\n\
               Last-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\nConnection: close\r\n\r\nhello"
        .to_owned();
    let server = Server::start(vec![cut]);
    let store = server.store(CloudOptions::new().retry(RetryPolicy::NONE));
    let err = store.get(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Transient, "{err}");
}

#[test]
fn a_408_is_transient() {
    let server = Server::start(vec![response(408, "")]);
    let store = server.store(CloudOptions::new().retry(RetryPolicy::NONE));
    assert_eq!(store.get(&key()).unwrap_err().kind(), ErrorKind::Transient);
}

#[test]
fn a_read_back_that_fails_transiently_repeats_the_create() {
    let server = Server::start(vec![
        response(412, ""),
        response(503, ""),
        response(412, ""),
        response(200, "m1"),
    ]);
    let store = server.store(CloudOptions::new().conditional_put(true));
    assert_eq!(
        store.put_if_absent(&key(), "m1".into()).unwrap(),
        PutOutcome::Created
    );
    let methods: Vec<String> = server.seen().into_iter().map(|s| s.method).collect();
    assert_eq!(methods, ["PUT", "GET", "PUT", "GET"]);
}

#[test]
fn an_object_name_over_1024_bytes_is_refused_before_any_request() {
    // `apps/` takes 5 bytes of the providers' 1024: a 1019-byte key fits, a 1020-byte one does not.
    let fits = Key::new(format!("{}/{}", "a".repeat(254), "b".repeat(764))).unwrap();
    assert_eq!(fits.as_str().len(), 1019);
    let too_long = Key::new(format!("{}/{}", "a".repeat(254), "b".repeat(765))).unwrap();
    let server = Server::start(vec![response(200, "x")]);
    let store = server.store(CloudOptions::new());
    let err = store.get(&too_long).unwrap_err();
    assert!(
        matches!(&err, Error::InvalidKey(e)
            if e.defect == persia_storage::KeyDefect::ObjectNameTooLong { len: 1025, max: 1024 }),
        "{err:?}"
    );
    assert!(server.seen().is_empty());
    assert_eq!(store.get(&fits).unwrap(), "x");
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_501_is_not_transient() {
    // Not implemented there: repeating cannot help. `Io` (12.1.4 may give it `Unsupported`).
    let server = Server::start(vec![response(501, ""), response(200, "never")]);
    let store = server.store(CloudOptions::new());
    let err = store.get(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err}");
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_redirect_without_location_is_io_and_not_retried() {
    // S3's answer to a bucket in another region than the store's.
    let server = Server::start(vec![response(301, ""), response(200, "never")]);
    let store = server.store(CloudOptions::new());
    let err = store.get(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err}");
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn an_azure_store_reads_the_container_and_prefix_it_names() {
    let server = Server::start(vec![response(200, "x")]);
    let store = server.store_at("az://acct/cont/apps", CloudOptions::new());
    assert_eq!(store.get(&key()).unwrap(), "x");
    let path = &server.seen()[0].path;
    assert!(
        path.ends_with("/cont/apps/manifests/00000000000000000001.mf"),
        "{path}"
    );
}

#[test]
fn a_gcs_store_reads_the_bucket_and_prefix_it_names() {
    let server = Server::start(vec![response(200, "x")]);
    let store = server.store_at("gs://bucket/apps", CloudOptions::new());
    assert_eq!(store.get(&key()).unwrap(), "x");
    // The object name is one percent-encoded segment (`apps%2Fmanifests%2F...`), which GCS decodes.
    let path = percent_decoded(&server.seen()[0].path);
    assert!(
        path.ends_with("/bucket/apps/manifests/00000000000000000001.mf"),
        "{path}"
    );
}

/// `text` with each `%XX` replaced by the byte it names.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            out.push(
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap(), 16).unwrap(),
            );
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn a_redirect_is_not_followed() {
    // SPEC §10.1.2 (ROADMAP 12.1.26): a 3xx is `Io`, and no request (its signature or a SAS query) reaches the host
    // the `Location` names.
    let target = Server::start(vec![response(200, "elsewhere")]);
    let location = format!(
        "{}/bucket/apps/segments/c/1.seg?sig=FAKE-SECRET",
        target.endpoint
    );
    let server = Server::start(vec![
        response_with(307, &format!("Location: {location}\r\n"), ""),
        response(200, "never"),
    ]);
    let store = server.store(CloudOptions::new());
    let err = store.get(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err}");
    assert_eq!(server.seen().len(), 1, "a 3xx is not retried");
    assert!(target.seen().is_empty(), "{:?}", target.seen());
}

#[test]
fn a_refused_conditional_create_names_the_provider_and_the_option() {
    // ROADMAP 12.1.7: the error says which provider, why and which option; so does one warning (12.1.4).
    let server = Server::start(vec![response(200, "never")]);
    let store = server.store(CloudOptions::new());
    let capture = common::capture::Capture::default();
    let err = capture
        .during(|| store.put_if_absent(&key(), "m1".into()))
        .unwrap_err();
    let reason = "S3: an overridden endpoint claims no atomic conditional create unless conditional_put(true) says so \
                  (CloudOptions::conditional_put)";
    assert_eq!(
        err.to_string(),
        format!("put_if_absent is not supported by this backend: {reason}")
    );
    assert_eq!(store.unsupported_reason(Op::PutIfAbsent), reason);
    let warnings: Vec<String> = capture
        .lines()
        .iter()
        .filter(|line| line.level == tracing::Level::WARN)
        .map(common::capture::Line::text)
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("S3") && warnings[0].contains("CloudOptions::conditional_put"),
        "{warnings:?}"
    );
}

#[test]
fn a_501_to_a_conditional_create_is_unsupported_and_not_retried() {
    // SPEC §10.1.2: the endpoint does not implement conditional creates. Any other 501 stays `Io`.
    let server = Server::start(vec![response(501, ""), response(200, "never")]);
    let store = server.store(CloudOptions::new().conditional_put(true));
    let capture = common::capture::Capture::default();
    let err = capture
        .during(|| store.put_if_absent(&key(), "m1".into()))
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::Unsupported {
                op: Op::PutIfAbsent,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        store.unsupported_reason(Op::PutIfAbsent),
        "S3: the endpoint answered 501 (not implemented) to a conditional create (CloudOptions::conditional_put)"
    );
    assert_eq!(server.seen().len(), 1);
    let warned = capture.lines().iter().any(|line| {
        line.level == tracing::Level::WARN
            && line.fields.contains("S3")
            && line.fields.contains("501")
            && line.fields.contains("CloudOptions::conditional_put")
    });
    assert!(warned, "{:?}", capture.texts());

    let server = Server::start(vec![response(501, ""), response(200, "never")]);
    let store = server.store(CloudOptions::new());
    assert_eq!(store.get(&key()).unwrap_err().kind(), ErrorKind::Io);
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn a_304_to_a_gcs_or_azure_create_finds_the_object() {
    // GCS and Azure can answer a conditional create that finds the object with 304; it is resolved by the read-back
    // as a 412 is (SPEC §10.1).
    for url in ["gs://bucket/apps", "az://acct/cont/apps"] {
        let server = Server::start(vec![response(304, ""), response(200, "m1")]);
        let store = server.store_at(url, CloudOptions::new().conditional_put(true));
        assert_eq!(
            store.put_if_absent(&key(), "m1".into()).unwrap(),
            PutOutcome::Created,
            "{url}: this writer's bytes"
        );
        let server = Server::start(vec![response(304, ""), response(200, "other")]);
        let store = server.store_at(url, CloudOptions::new().conditional_put(true));
        assert_eq!(
            store.put_if_absent(&key(), "m1".into()).unwrap(),
            PutOutcome::AlreadyExists,
            "{url}: another writer's bytes"
        );
        let seen = server.seen();
        assert_eq!(seen.len(), 2, "{url}: {seen:?}");
        assert_eq!(seen[1].method, "GET", "{url}");
    }
}

#[test]
fn a_501_to_a_gcs_or_azure_conditional_create_is_unsupported_not_retried_and_withdraws_the_capability()
 {
    // SPEC §10.1.2: a 501 to a conditional create is `Unsupported` for every provider, not only S3; the store's retry
    // policy (the default, 5 attempts) does not repeat it.
    for (url, provider) in [
        ("gs://bucket/apps", "GCS"),
        ("az://acct/cont/apps", "Azure Blob Storage"),
    ] {
        let server = Server::start(vec![response(501, ""), response(200, "never")]);
        let store = server.store_at(url, CloudOptions::new().conditional_put(true));
        let capture = common::capture::Capture::default();
        let err = capture
            .during(|| store.put_if_absent(&key(), "m1".into()))
            .unwrap_err();
        assert!(
            matches!(
                err,
                Error::Unsupported {
                    op: Op::PutIfAbsent,
                    ..
                }
            ),
            "{url}: {err:?}"
        );
        let seen = server.seen();
        assert_eq!(seen.len(), 1, "{url}: {seen:?}");
        assert_eq!(seen[0].method, "PUT", "{url}");
        let warned = capture.lines().iter().any(|line| {
            line.level == tracing::Level::WARN
                && line.fields.contains(provider)
                && line.fields.contains("501")
                && line.fields.contains("CloudOptions::conditional_put")
        });
        assert!(warned, "{url}: {:?}", capture.texts());
        // The 501 withdraws the capability for the store's life: the next create is refused before any request, and
        // the warning is not repeated (once per store).
        assert!(!store.capabilities().conditional_put, "{url}");
        let again = capture
            .during(|| store.put_if_absent(&key(), "m1".into()))
            .unwrap_err();
        assert_eq!(again.kind(), ErrorKind::Unsupported, "{url}");
        assert_eq!(
            server.seen().len(),
            1,
            "{url}: the second create sent a request"
        );
        let warnings = capture
            .lines()
            .iter()
            .filter(|line| line.level == tracing::Level::WARN)
            .count();
        assert_eq!(warnings, 1, "{url}: {:?}", capture.texts());
    }
}

#[test]
fn a_501_to_a_plain_put_is_io_and_not_retried_for_every_provider() {
    // Only a conditional create's 501 means "conditional writes are not implemented"; a plain put's is `Io`.
    for url in [
        "s3://bucket/apps",
        "gs://bucket/apps",
        "az://acct/cont/apps",
    ] {
        let server = Server::start(vec![response(501, ""), response(200, "never")]);
        let store = server.store_at(url, CloudOptions::new());
        let err = store.put(&key(), "m1".into()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Io, "{url}: {err:?}");
        assert_eq!(server.seen().len(), 1, "{url}");
    }
}

/// A plain HTTP proxy on localhost that counts the connections it gets and answers none (a store's request through it
/// fails).
fn counting_proxy() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&connections);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            count.fetch_add(1, Ordering::SeqCst);
            let mut line = String::new();
            drop(BufReader::new(&stream).read_line(&mut line));
            drop(stream);
        }
    });
    (endpoint, connections)
}

/// Options for a store on its provider's own endpoint, every request through `proxy`.
fn through_proxy(proxy: &str) -> CloudOptions {
    CloudOptions::new()
        .environment(Environment::empty())
        .skip_signature(true)
        .proxy(Proxy::url(proxy.to_owned()))
        .retry(RetryPolicy::NONE)
        .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
        .jitter_seed(7)
}

#[test]
fn a_providers_own_endpoint_with_conditional_put_off_refuses_put_if_absent_without_a_request() {
    // SPEC §10.1.2, Capabilities: `conditional_put(false)` takes the capability away from the providers' own endpoints
    // too, and `put_if_absent` is then `Unsupported` before any request. Every request of these stores would go
    // through the counting proxy (none goes off the machine: the call never sends one).
    let (proxy, connections) = counting_proxy();
    for (url, provider) in [
        ("s3://bucket/apps", "S3"),
        ("gs://bucket/apps", "GCS"),
        ("az://acct/cont/apps", "Azure Blob Storage"),
    ] {
        let store = CloudStorage::open(
            &CloudUrl::parse(url).unwrap(),
            through_proxy(&proxy).conditional_put(false),
        )
        .unwrap();
        assert!(!store.capabilities().conditional_put, "{url}");
        let capture = common::capture::Capture::default();
        let err = capture
            .during(|| store.put_if_absent(&key(), "m1".into()))
            .unwrap_err();
        assert!(
            matches!(
                err,
                Error::Unsupported {
                    op: Op::PutIfAbsent,
                    ..
                }
            ),
            "{url}: {err:?}"
        );
        assert_eq!(
            connections.load(Ordering::SeqCst),
            0,
            "{url}: a request was sent"
        );
        let warnings: Vec<String> = capture
            .lines()
            .iter()
            .filter(|line| line.level == tracing::Level::WARN && line.target == "persia_cloud")
            .map(common::capture::Line::text)
            .collect();
        assert!(
            warnings.len() == 1
                && warnings[0].contains(provider)
                && warnings[0].contains("CloudOptions::conditional_put"),
            "{url}: {warnings:?}"
        );
        // Without the option the provider's own endpoint claims it.
        let claimed =
            CloudStorage::open(&CloudUrl::parse(url).unwrap(), through_proxy(&proxy)).unwrap();
        assert!(claimed.capabilities().conditional_put, "{url}");
    }
    // The control: a call that does send a request reaches the proxy, so the count above would have seen one. (S3 and
    // GCS only: unsigned, they fetch no credential, which could leave the machine.)
    for url in ["s3://bucket/apps", "gs://bucket/apps"] {
        let before = connections.load(Ordering::SeqCst);
        let store =
            CloudStorage::open(&CloudUrl::parse(url).unwrap(), through_proxy(&proxy)).unwrap();
        let err = store.get(&key()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Transient, "{url}: {err:?}");
        assert!(
            connections.load(Ordering::SeqCst) > before,
            "{url}: the proxy saw nothing"
        );
    }
}

const PROVIDERS: [&str; 3] = [
    "s3://bucket/apps",
    "gs://bucket/apps",
    "az://acct/cont/apps",
];

fn claiming() -> CloudOptions {
    CloudOptions::new()
        .conditional_put(true)
        .compare_and_swap(true)
}

/// An answer about the object's `n`th version, in the header each provider names it in.
fn nth_version(status: u16, n: u8, body: &str) -> String {
    response_with(status, &format!("x-goog-generation: 4{n}\r\n"), body)
        .replace("\"e1\"", &format!("\"e{n}\""))
}

/// How the store at `url` names it.
fn name_of(url: &str, n: u8) -> String {
    if url.starts_with("gs") {
        format!("4{n}")
    } else {
        format!("\"e{n}\"")
    }
}

/// A store on `server` that claims conditional writes, and the version its first read names.
fn read_version(server: &Server, url: &str) -> (CloudStorage, ObjectVersion) {
    let store = server.store_at(url, claiming());
    let (data, version) = store.get_versioned(&key()).unwrap();
    assert_eq!(data, "one");
    (store, version)
}

const GENERATION: &str = "x-goog-generation: 41\r\n";

#[test]
fn the_conditional_update_names_the_version_each_provider_compares() {
    // SPEC §11.3: `If-Match` with the ETag, and GCS's generation.
    for (url, header, value) in [
        ("s3://bucket/apps", "if-match", "\"e1\""),
        ("az://acct/cont/apps", "if-match", "\"e1\""),
        ("gs://bucket/apps", "x-goog-if-generation-match", "41"),
    ] {
        let server = Server::start(vec![
            response_with(200, GENERATION, "one"),
            response_with(200, "x-goog-generation: 42\r\n", ""),
        ]);
        let (store, version) = read_version(&server, url);
        let next = store
            .put_if_version(&key(), "two".into(), &version)
            .unwrap();
        let wanted = if url.starts_with("gs") {
            "42"
        } else {
            "\"e1\""
        };
        assert_eq!(next.as_str(), wanted, "{url}");
        let seen = server.seen();
        assert_eq!(seen.len(), 2, "{url}: {seen:?}");
        assert_eq!(seen[1].method, "PUT", "{url}");
        assert_eq!(seen[1].header(header), Some(value), "{url}: {seen:?}");
    }
}

#[test]
fn a_gcs_update_whose_answer_names_no_generation_is_read_back() {
    // Its ETag is no version there: an update naming it would lose every time, and the lease with it.
    let server = Server::start(vec![
        response_with(200, GENERATION, "one"),
        response(200, ""),
        response_with(200, "x-goog-generation: 42\r\n", "two"),
    ]);
    let (store, version) = read_version(&server, "gs://bucket/apps");
    let next = store
        .put_if_version(&key(), "two".into(), &version)
        .unwrap();
    assert_eq!(next.as_str(), "42");
    // A read that names none either has no version to give.
    let server = Server::start(vec![response(200, "one")]);
    let store = server.store_at("gs://bucket/apps", claiming());
    let err = store.get_versioned(&key()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err:?}");
}

#[test]
fn a_lost_answer_to_an_update_is_resolved_by_the_bytes_found() {
    // SPEC §10.1: the first attempt was applied and its answer lost; the retry finds another version.
    for url in PROVIDERS {
        for (found, wins) in [("two", true), ("theirs", false)] {
            let server = Server::start(vec![
                nth_version(200, 1, "one"),
                response(503, ""),
                response(412, ""),
                nth_version(200, 2, found),
            ]);
            let (store, version) = read_version(&server, url);
            let swapped = store.put_if_version(&key(), "two".into(), &version);
            if wins {
                assert_eq!(swapped.unwrap().as_str(), name_of(url, 2));
            } else {
                assert_eq!(swapped.unwrap_err().kind(), ErrorKind::Conflict, "{url}");
            }
            assert_eq!(server.seen().len(), 4, "{url}");
        }
    }
}

#[test]
fn a_swap_is_retried_for_ten_seconds_at_most() {
    // SPEC §10.1.2: without a request budget too, so who holds a lease hears of it in time.
    let clock = Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH));
    let server = Server::start(vec![response(503, ""); 50]);
    let policy = RetryPolicy {
        max_attempts: 50,
        base_delay: Duration::from_secs(2),
        max_delay: Duration::from_secs(5),
    };
    let options = claiming()
        .environment(Environment::empty())
        .endpoint(server.endpoint.clone())
        .allow_http(true)
        .skip_signature(true)
        .retry(policy)
        .clock(Arc::<ManualClock>::clone(&clock))
        .jitter_seed(7);
    let url = CloudUrl::parse("s3://bucket/apps").unwrap();
    let store = CloudStorage::open(&url, options).unwrap();
    let version = ObjectVersion::new("\"e1\"");
    for call in [
        store.get_versioned(&key()).map(drop),
        store
            .put_if_version(&key(), "two".into(), &version)
            .map(drop),
    ] {
        assert_eq!(call.unwrap_err().kind(), ErrorKind::Transient);
    }
    let took = clock.monotonic();
    assert!(took <= Duration::from_secs(20), "{took:?} for the two");
    assert!(server.seen().len() > 2, "it was retried");
}

#[test]
fn an_update_refused_while_the_version_stands_is_repeated() {
    // S3's 409 ConditionalRequestConflict: a write in flight, which then failed. Nobody won, so nobody lost.
    for (url, status) in PROVIDERS.iter().flat_map(|url| [(url, 409), (url, 412)]) {
        let server = Server::start(vec![
            nth_version(200, 1, "one"),
            response(status, ""),
            nth_version(200, 1, "one"),
            nth_version(200, 2, ""),
        ]);
        let (store, version) = read_version(&server, url);
        let next = store
            .put_if_version(&key(), "two".into(), &version)
            .unwrap();
        assert_eq!(next.as_str(), name_of(url, 2), "{url} {status}");
        assert_eq!(server.seen().len(), 4, "{url} {status}");
    }
}

#[test]
fn a_501_to_a_conditional_update_withdraws_that_capability_alone() {
    for (url, provider) in PROVIDERS
        .into_iter()
        .zip(["S3", "GCS", "Azure Blob Storage"])
    {
        let server = Server::start(vec![nth_version(200, 1, "one"), response(501, "")]);
        let (store, version) = read_version(&server, url);
        let err = store
            .put_if_version(&key(), "two".into(), &version)
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported, "{err:?}");
        assert_eq!(
            store.unsupported_reason(Op::PutIfVersion),
            format!(
                "{provider}: the endpoint answered 501 (not implemented) to a conditional update \
                 (CloudOptions::compare_and_swap)"
            )
        );
        let capabilities = store.capabilities();
        assert!(capabilities.conditional_put && !capabilities.compare_and_swap);
        assert_eq!(
            store.get_versioned(&key()).unwrap_err().kind(),
            ErrorKind::Unsupported
        );
        assert_eq!(server.seen().len(), 2, "refused before any request");
    }
}

#[test]
fn an_overridden_endpoint_claims_no_compare_and_swap_by_default() {
    // Nor does one that says it honours a conditional create: it can honour that and ignore `If-Match`.
    let server = Server::start(vec![]);
    let store = server.store(CloudOptions::new().conditional_put(true));
    assert!(!store.capabilities().compare_and_swap);
    assert_eq!(
        store.unsupported_reason(Op::GetVersioned),
        "S3: an overridden endpoint claims no atomic conditional update unless compare_and_swap(true) says so \
         (CloudOptions::compare_and_swap)"
    );
    let version = ObjectVersion::new("\"e1\"");
    for err in [
        store.get_versioned(&key()).unwrap_err(),
        store
            .put_if_version(&key(), "two".into(), &version)
            .unwrap_err(),
    ] {
        assert_eq!(err.kind(), ErrorKind::Unsupported, "{err:?}");
    }
    assert!(server.seen().is_empty());
}
