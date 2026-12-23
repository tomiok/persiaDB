//! `CloudStorage` over the real S3 path (`object_store`'s S3 client, Persia's HTTP client, the I/O thread) against a
//! scripted HTTP server on localhost (ROADMAP 12.1.1; SPEC §10.1.2): the status codes the store maps, the retries it
//! makes (only its own policy's), and the conditional create with its read-back. No emulator (that is ROADMAP 12.2.4),
//! no TLS (12.1.10), no runtime in the test: the server is a std thread.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use persia_cloud::{CloudOptions, CloudStorage};
use persia_storage::retry::{ManualClock, RetryPolicy};
use persia_storage::{CloudUrl, Error, ErrorKind, Key, PutOutcome, Storage};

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
        let url = CloudUrl::parse("s3://bucket/apps").unwrap();
        let options = options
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
fn a_delete_answered_by_404_is_done_and_not_retried() {
    // S3 answers a missing key's DELETE with 204, GCS and Azure with 404: SPEC §10.1 makes both a success.
    let server = Server::start(vec![response(404, ""), response(500, "never")]);
    let store = server.store(CloudOptions::new());
    store.delete(&key()).unwrap();
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "DELETE");
}

#[test]
fn a_403_is_a_permission_error_and_not_retried() {
    let server = Server::start(vec![response(403, ""), response(200, "never")]);
    let store = server.store(CloudOptions::new());
    let err = store.get(&key()).unwrap_err();
    let Error::Io { source, .. } = &err else {
        panic!("{err:?}")
    };
    assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(server.seen().len(), 1);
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
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let url = CloudUrl::parse("s3://bucket").unwrap();
    let options = CloudOptions::new()
        .endpoint(endpoint)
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
        .endpoint(server.endpoint.clone())
        .skip_signature(true)
        .retry(RetryPolicy::NONE);
    let refused = CloudStorage::open(&url, options).map(|store| store.get(&key()));
    assert!(
        !matches!(refused, Ok(Ok(_))),
        "an http:// endpoint was used without allow_http"
    );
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
