//! The timeouts and the request budget of SPEC §10.1.2 and §10.1 (ROADMAP 12.1.5), against scripted HTTP/1.1 servers
//! written on raw sockets: a server that never answers, a download and an upload that keep moving past the idle
//! timeout, ones that stall, a response that does not parse, and a store whose retries a budget ends.
//!
//! The idle timeouts here are short (a second at most) so a test finishes in a few seconds; `bounded` is a hang
//! detector, never a pacing device. A test that must succeed while a server paces itself with sleeps keeps each gap
//! at a tenth of the idle timeout or less: a loaded macOS runner stretched 15 ms sleeps to about 100 ms. `TCP_USER_TIMEOUT` is off in these stores, so a stalled upload proves the idle
//! timeout fired and not the kernel.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use persia_cloud::{CloudOptions, CloudStorage, Environment, OpenError, Proxy};
use persia_storage::retry::{Clock, ManualClock, RetryPolicy};
use persia_storage::{CloudUrl, ErrorKind, Key, KeyPrefix, ObjectVersion, Storage};

use common::bounded;

fn key() -> Key {
    Key::new("segments/c/1.seg").unwrap()
}

/// A server on localhost that runs `serve` on each connection it accepts, on a thread of its own. The returned sender,
/// once dropped (at the end of the test), releases any connection a script holds open.
fn server(
    serve: impl Fn(BufReader<TcpStream>, &mpsc::Receiver<()>) + Send + Sync + 'static,
) -> (String, mpsc::Sender<()>, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (release, released) = mpsc::channel::<()>();
    let released = Arc::new(Mutex::new(released));
    let serve = Arc::new(serve);
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepted);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            count.fetch_add(1, Ordering::SeqCst);
            let (serve, released) = (Arc::clone(&serve), Arc::clone(&released));
            thread::spawn(move || {
                let released = released.lock().unwrap();
                serve(BufReader::new(stream), &released);
            });
        }
    });
    (endpoint, release, accepted)
}

/// Reads a request's head and returns its `Content-Length`.
fn read_head(reader: &mut BufReader<TcpStream>) -> usize {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return length;
        }
        let line = line.trim_end();
        if line.is_empty() {
            return length;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
}

fn ok_head(len: usize) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nETag: \"e1\"\r\nLast-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\n\
         Connection: close\r\n\r\n"
    )
}

/// A store on `endpoint` with `idle` as its idle timeout and one attempt per call.
fn store(endpoint: &str, idle: Duration) -> CloudStorage {
    store_with(endpoint, CloudOptions::new().idle_timeout(idle))
}

fn store_with(endpoint: &str, options: CloudOptions) -> CloudStorage {
    let url = CloudUrl::parse("s3://bucket/apps").unwrap();
    let options = options
        .environment(Environment::empty())
        .endpoint(endpoint.to_owned())
        .allow_http(true)
        .skip_signature(true)
        .conditional_put(true)
        .compare_and_swap(true)
        .retry(RetryPolicy::NONE)
        .tcp_user_timeout(false)
        .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
        .jitter_seed(7);
    CloudStorage::open(&url, options).unwrap()
}

#[test]
fn a_server_that_never_answers_fails_after_the_idle_timeout() {
    let (endpoint, _release, _) = server(|mut reader, released| {
        read_head(&mut reader);
        // Holds the connection open, unanswered, until the test ends.
        released.recv().unwrap_or_default();
    });
    let idle = Duration::from_millis(300);
    let (kind, took) = bounded("an unanswered get", Duration::from_secs(30), move || {
        let store = store(&endpoint, idle);
        let start = Instant::now();
        let kind = store.get(&key()).unwrap_err().kind();
        (kind, start.elapsed())
    });
    assert_eq!(kind, ErrorKind::Transient);
    assert!(took >= idle, "{took:?}");
}

#[test]
fn a_download_that_keeps_moving_is_never_cut_off() {
    // 40 bytes, 1 every 60 ms: at least 2.4 s in all, four idle timeouts of 600 ms, each gap a tenth of one so a loaded
    // machine keeps the margin (SPEC §10.1.2: no limit on a whole request).
    let (endpoint, _release, _) = server(|mut reader, _| {
        read_head(&mut reader);
        let mut stream = reader.into_inner();
        stream.write_all(ok_head(40).as_bytes()).unwrap();
        for i in 0..40u8 {
            thread::sleep(Duration::from_millis(60));
            stream.write_all(&[i]).unwrap();
            stream.flush().unwrap();
        }
    });
    let got = bounded("a slow download", Duration::from_secs(30), move || {
        store(&endpoint, Duration::from_millis(600)).get(&key())
    })
    .unwrap();
    let want: Vec<u8> = (0..40u8).collect();
    assert_eq!(got, Bytes::from(want));
}

#[test]
fn a_download_that_stalls_fails_after_the_idle_timeout() {
    let (endpoint, _release, _) = server(|mut reader, released| {
        read_head(&mut reader);
        let mut stream = reader.into_inner();
        stream.write_all(ok_head(40).as_bytes()).unwrap();
        stream.write_all(&[1; 4]).unwrap();
        stream.flush().unwrap();
        released.recv().unwrap_or_default();
    });
    let kind = bounded("a stalled download", Duration::from_secs(30), move || {
        store(&endpoint, Duration::from_millis(300))
            .get(&key())
            .unwrap_err()
            .kind()
    });
    assert_eq!(kind, ErrorKind::Transient);
}

/// The upload's size: far over the sockets' buffers (several MiB on loopback), so the client's pace is the server's.
const BIG: usize = 32 * 1024 * 1024;

#[test]
fn an_upload_longer_than_the_idle_timeout_succeeds_while_it_moves() {
    // The server reads 256 KiB every 15 ms up to the last 16 MiB: about 2 s for 48 MiB, twice the idle timeout.
    // reqwest's read timeout, which ran from the request's start to its response headers, failed every such upload
    // (SPEC §10.1.2 before ROADMAP 12.1.5). The last 16 MiB, more than the sockets and the HTTP stack buffer, are read
    // at full speed: once the last piece is taken, the bytes still buffered must reach the server and its answer come
    // back within one idle timeout, which a slow reader would make a race on a loaded machine.
    const SIZE: usize = 48 * 1024 * 1024;
    const TAIL: usize = 16 * 1024 * 1024;
    let (endpoint, _release, _) = server(|mut reader, _| {
        let length = read_head(&mut reader);
        let mut chunk = vec![0; 256 * 1024];
        let mut left = length;
        while left > 0 {
            let n = left.min(chunk.len());
            reader.read_exact(&mut chunk[..n]).unwrap();
            left -= n;
            if left > TAIL {
                thread::sleep(Duration::from_millis(15));
            }
        }
        let mut stream = reader.into_inner();
        stream.write_all(ok_head(0).as_bytes()).unwrap();
    });
    let (out, took) = bounded("a slow upload", Duration::from_secs(60), move || {
        let store = store(&endpoint, Duration::from_secs(1));
        let start = Instant::now();
        let out = store.put(&key(), Bytes::from(vec![9u8; SIZE]));
        (out, start.elapsed())
    });
    out.unwrap();
    assert!(
        took > Duration::from_secs(1),
        "the upload took {took:?}: not past one idle timeout, so it proves nothing"
    );
}

#[test]
fn an_upload_that_stalls_fails_after_the_idle_timeout() {
    // The server reads the head and 1 MiB, then stops reading: the client's buffers fill and no piece is taken.
    let (endpoint, _release, _) = server(|mut reader, released| {
        read_head(&mut reader);
        let mut first = vec![0; 1024 * 1024];
        reader.read_exact(&mut first).unwrap();
        released.recv().unwrap_or_default();
    });
    let kind = bounded("a stalled upload", Duration::from_secs(30), move || {
        store(&endpoint, Duration::from_millis(500))
            .put(&key(), Bytes::from(vec![9u8; BIG]))
            .unwrap_err()
            .kind()
    });
    assert_eq!(kind, ErrorKind::Transient);
}

#[test]
fn a_response_that_does_not_parse_is_transient() {
    // SPEC §10.1.2: a response the HTTP stack cannot parse is `Transient` (it was `Io` before ROADMAP 12.1.5).
    let (endpoint, _release, _) = server(|mut reader, _| {
        read_head(&mut reader);
        let mut stream = reader.into_inner();
        stream.write_all(b"NOT HTTP AT ALL\r\n\r\n").unwrap();
    });
    let kind = bounded("a garbled response", Duration::from_secs(30), move || {
        store(&endpoint, Duration::from_secs(5))
            .get(&key())
            .unwrap_err()
            .kind()
    });
    assert_eq!(kind, ErrorKind::Transient);
}

#[test]
fn a_timeout_out_of_its_range_fails_the_open() {
    let url = CloudUrl::parse("s3://bucket/apps").unwrap();
    for (options, option) in [
        (
            CloudOptions::new().connect_timeout(Duration::ZERO),
            "connect_timeout",
        ),
        (
            CloudOptions::new().idle_timeout(Duration::from_micros(999)),
            "idle_timeout",
        ),
        (
            CloudOptions::new().idle_timeout(Duration::from_secs(3601)),
            "idle_timeout",
        ),
    ] {
        match CloudStorage::open(&url, options) {
            Err(OpenError::InvalidOption { option: named, .. }) => assert_eq!(named, option),
            other => panic!("{option}: {other:?}"),
        }
    }
    let edges = CloudOptions::new()
        .connect_timeout(Duration::from_millis(1))
        .idle_timeout(Duration::from_secs(3600));
    CloudStorage::open(&url, edges.environment(Environment::empty())).unwrap();
}

/// A server answering every request with 503, counting them.
fn always_503() -> (String, Arc<AtomicUsize>, mpsc::Sender<()>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&requests);
    let (endpoint, release, _) = server(move |mut reader, _| {
        read_head(&mut reader);
        count.fetch_add(1, Ordering::SeqCst);
        let mut stream = reader.into_inner();
        drop(stream.write_all(b"HTTP/1.1 503 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    });
    (endpoint, requests, release)
}

#[test]
fn a_request_budget_ends_the_retries_and_the_first_attempt_always_runs() {
    // SPEC §10.1: no retry starts past the budget, on the policy's clock (a manual one here: its sleeps move it). The
    // policy alone would make 10 attempts.
    let policy = RetryPolicy {
        max_attempts: 10,
        base_delay: Duration::from_millis(100),
        max_delay: Duration::from_millis(100),
    };
    let attempts = |budget: Option<Duration>| {
        let (endpoint, requests, _release) = always_503();
        let url = CloudUrl::parse("s3://bucket/apps").unwrap();
        let mut options = CloudOptions::new()
            .environment(Environment::empty())
            .endpoint(endpoint)
            .allow_http(true)
            .skip_signature(true)
            .retry(policy)
            .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
            .jitter_seed(11);
        if let Some(budget) = budget {
            options = options.request_budget(budget);
        }
        let store = CloudStorage::open(&url, options).unwrap();
        let err = store.get(&key()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Transient, "{err}");
        requests.load(Ordering::SeqCst)
    };
    assert_eq!(attempts(None), 10, "unlimited: max_attempts is the bound");
    assert_eq!(
        attempts(Some(Duration::ZERO)),
        1,
        "the first attempt always runs"
    );
    let some = attempts(Some(Duration::from_millis(250)));
    assert!(
        (2..10).contains(&some),
        "{some} attempts within 250 ms of 0..=100 ms waits"
    );
}

// End to end through every `Storage` call (ROADMAP 12.1.3-12.1.5 integration pass): the idle timeout on each call, the
// retry a timeout leads to, the connect timeout, and the request budget as a bound of each call.

/// Holds scripted connections until it is opened: by the test, or by [`OpenOnDrop`] when the test ends (a failing one
/// included), so no server thread is left waiting on a test that is gone.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    fn wait(&self) {
        let (open, changed) = &*self.0;
        let mut open = open.lock().unwrap_or_else(PoisonError::into_inner);
        while !*open {
            open = changed.wait(open).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn open(&self) {
        let (open, changed) = &*self.0;
        *open.lock().unwrap_or_else(PoisonError::into_inner) = true;
        changed.notify_all();
    }
}

struct OpenOnDrop(Gate);

impl Drop for OpenOnDrop {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// A server on localhost that runs `serve(n, connection)` for its `n`-th connection (from 0), each on a thread of its
/// own and concurrently with the others (`server`'s connections take turns), so a script can hold one connection while
/// the store's retry is answered on the next.
fn concurrent_server(
    serve: impl Fn(usize, BufReader<TcpStream>) + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let serve = Arc::new(serve);
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepted);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let n = count.fetch_add(1, Ordering::SeqCst);
            let serve = Arc::clone(&serve);
            thread::spawn(move || serve(n, BufReader::new(stream)));
        }
    });
    (endpoint, accepted)
}

/// A request's method, target, `Range` and body length.
#[derive(Debug, Clone, Default)]
struct Head {
    method: String,
    target: String,
    range: Option<String>,
    length: usize,
}

fn request_head(reader: &mut BufReader<TcpStream>) -> Head {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap_or(0);
    let mut parts = line.split_whitespace();
    let mut head = Head {
        method: parts.next().unwrap_or_default().to_owned(),
        target: parts.next().unwrap_or_default().to_owned(),
        ..Head::default()
    };
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return head;
        }
        let line = line.trim_end();
        if line.is_empty() {
            return head;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                head.length = value.trim().parse().unwrap();
            } else if name.eq_ignore_ascii_case("range") {
                head.range = Some(value.trim().to_owned());
            }
        }
    }
}

/// Reads and drops `length` bytes of body, or what comes before the client closes.
fn drain(reader: &mut BufReader<TcpStream>, length: usize) {
    let mut left = length;
    let mut chunk = vec![0; 64 * 1024];
    while left > 0 {
        match reader.read(&mut chunk[..left.min(64 * 1024)]) {
            Ok(0) | Err(_) => return,
            Ok(n) => left -= n,
        }
    }
}

/// Reads until the client closes the connection (end of stream or a reset): the sign the store let it go.
fn read_to_close(reader: &mut BufReader<TcpStream>) {
    let mut chunk = vec![0; 64 * 1024];
    while let Ok(n) = reader.read(&mut chunk) {
        if n == 0 {
            return;
        }
    }
}

/// A store on `endpoint` with `options`, over HTTP, unsigned, with conditional creates and without `TCP_USER_TIMEOUT`.
/// Unlike `store_with` it leaves the retry policy, the clock and the budget to `options`.
fn open_store(endpoint: &str, options: CloudOptions) -> CloudStorage {
    let url = CloudUrl::parse("s3://bucket/apps").unwrap();
    let options = options
        .environment(Environment::empty())
        .endpoint(endpoint.to_owned())
        .allow_http(true)
        .skip_signature(true)
        .conditional_put(true)
        .compare_and_swap(true)
        .tcp_user_timeout(false)
        .jitter_seed(7);
    CloudStorage::open(&url, options).unwrap()
}

/// One `Storage` call of each kind, by name, and the method its first request uses.
type Call = fn(&CloudStorage) -> Result<(), persia_storage::Error>;

fn calls() -> Vec<(&'static str, &'static str, Call)> {
    vec![
        ("get", "GET", |s| s.get(&key()).map(drop)),
        ("get_range", "GET", |s| s.get_range(&key(), 0..10).map(drop)),
        // An empty range reads the object's size only.
        ("get_range of nothing", "HEAD", |s| {
            s.get_range(&key(), 0..0).map(drop)
        }),
        ("put", "PUT", |s| s.put(&key(), Bytes::from_static(b"data"))),
        ("put_if_absent", "PUT", |s| {
            s.put_if_absent(&key(), Bytes::from_static(b"data"))
                .map(drop)
        }),
        ("list", "GET", |s| {
            s.list(&KeyPrefix::new("segments/").unwrap()).map(drop)
        }),
        ("delete", "DELETE", |s| s.delete(&key())),
        ("get_versioned", "GET", |s| {
            s.get_versioned(&key()).map(drop)
        }),
        ("put_if_version", "PUT", swap),
    ]
}

fn swap(store: &CloudStorage) -> Result<(), persia_storage::Error> {
    let version = ObjectVersion::new("\"e1\"");
    store
        .put_if_version(&key(), Bytes::from_static(b"data"), &version)
        .map(drop)
}

#[test]
fn a_swap_is_given_up_on_while_a_lease_can_still_be_renewed() {
    // SPEC §10.1.2: 5 s for the whole request, where the idle timeout would allow 30 s. The two wait at the same time.
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        let head = request_head(&mut reader);
        drain(&mut reader, head.length);
        gate.wait();
    });
    let results = bounded("unanswered swaps", Duration::from_secs(60), move || {
        let store = open_store(&endpoint, CloudOptions::new().retry(RetryPolicy::NONE));
        let store = &store;
        let calls: [Call; 2] = [|s| s.get_versioned(&key()).map(drop), swap];
        thread::scope(|scope| {
            calls
                .map(|call| scope.spawn(move || timed(store, call)))
                .map(|waiting| waiting.join().unwrap())
        })
    });
    for (out, took) in results {
        assert_eq!(out, Err(ErrorKind::Transient));
        assert!(
            took >= Duration::from_secs(5) && took < Duration::from_secs(25),
            "{took:?}"
        );
    }
}

/// Runs `call` once and returns its error kind and how long it took.
fn timed(store: &CloudStorage, call: Call) -> (Result<(), ErrorKind>, Duration) {
    let start = Instant::now();
    let out = call(store).map_err(|err| err.kind());
    (out, start.elapsed())
}

#[test]
fn every_call_to_a_server_that_takes_the_request_and_never_answers_fails_transient_after_the_idle_timeout()
 {
    // SPEC §10.1.2: once a request has started, no progress for the idle timeout fails it `Transient`. The server takes
    // the whole request, its body included, so only the answer is missing (the wait after the last piece of an upload).
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    // Sent, not pushed to a shared list, so the check below waits for a server thread the machine scheduled late.
    let (log, methods) = mpsc::channel();
    let log = Mutex::new(log);
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        let head = request_head(&mut reader);
        drain(&mut reader, head.length);
        log.lock().unwrap().send(head.method).unwrap();
        gate.wait();
    });
    let idle = Duration::from_millis(200);
    let results = bounded("unanswered calls", Duration::from_secs(60), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(idle)
                .retry(RetryPolicy::NONE),
        );
        calls()
            .into_iter()
            .map(|(name, method, call)| {
                let (out, took) = timed(&store, call);
                (name, method, out, took)
            })
            .collect::<Vec<_>>()
    });
    for (name, _, out, took) in &results {
        assert_eq!(*out, Err(ErrorKind::Transient), "{name}");
        assert!(
            *took >= idle && *took < idle + Duration::from_secs(10),
            "{name}: {took:?}"
        );
    }
    let want: Vec<&str> = results.iter().map(|(_, method, _, _)| *method).collect();
    let seen: Vec<String> = want
        .iter()
        .map(|_| methods.recv_timeout(Duration::from_secs(30)).unwrap())
        .collect();
    assert_eq!(seen, want, "one request per call");
    assert!(methods.try_recv().is_err(), "one request per call");
}

/// Writes `head`, then `body` in `pieces` pieces, waiting `gap` before each: a transfer that keeps moving.
fn trickle(stream: &mut TcpStream, head: &str, body: &[u8], pieces: usize, gap: Duration) {
    stream.write_all(head.as_bytes()).unwrap();
    stream.flush().unwrap();
    for piece in body.chunks(body.len().div_ceil(pieces)) {
        thread::sleep(gap);
        stream.write_all(piece).unwrap();
        stream.flush().unwrap();
    }
}

fn ranged_head(range: std::ops::Range<usize>, size: usize) -> String {
    format!(
        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{size}\r\nETag: \"e1\"\r\n\
         Last-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\nConnection: close\r\n\r\n",
        range.len(),
        range.start,
        range.end - 1
    )
}

/// A one-page S3 listing of `apps/segments/` with three objects.
fn listing() -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult><Name>bucket</Name>\
         <Prefix>apps/segments/</Prefix><KeyCount>3</KeyCount><IsTruncated>false</IsTruncated>",
    );
    for name in ["a", "b", "c"] {
        xml.push_str("<Contents><Key>apps/segments/");
        xml.push_str(name);
        xml.push_str(
            ".seg</Key><LastModified>2026-12-23T10:00:00.000Z</LastModified><ETag>\"e1\"</ETag><Size>3</Size>\
             </Contents>",
        );
    }
    xml.push_str("</ListBucketResult>");
    xml
}

fn listing_head(len: usize) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    )
}

#[test]
fn a_ranged_download_whose_headers_and_pieces_each_come_within_the_idle_timeout_succeeds() {
    // Headers after a tenth of an idle timeout, then 40 bytes in 40 pieces 60 ms apart: over three idle timeouts of
    // 600 ms in all, every gap a tenth of one so a loaded machine keeps the margin (SPEC §10.1.2: the headers and each
    // piece of the body are progress).
    let body: Vec<u8> = (0..40u8).collect();
    let sent = body.clone();
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        let head = request_head(&mut reader);
        assert_eq!(head.range.as_deref(), Some("bytes=10-49"));
        thread::sleep(Duration::from_millis(60));
        let mut stream = reader.into_inner();
        trickle(
            &mut stream,
            &ranged_head(10..50, 100),
            &sent,
            40,
            Duration::from_millis(60),
        );
    });
    let idle = Duration::from_millis(600);
    let (got, took) = bounded(
        "a slow ranged download",
        Duration::from_secs(30),
        move || {
            let store = open_store(
                &endpoint,
                CloudOptions::new()
                    .idle_timeout(idle)
                    .retry(RetryPolicy::NONE),
            );
            let start = Instant::now();
            let got = store
                .get_range(&key(), 10..50)
                .map(|source| source.to_vec());
            (got, start.elapsed())
        },
    );
    assert_eq!(got.unwrap(), body);
    assert!(took > idle * 3, "{took:?}: not past three idle timeouts");
}

#[test]
fn a_listing_whose_body_trickles_within_the_idle_timeout_succeeds() {
    // The listing in about 32 pieces 60 ms apart: over two idle timeouts of 600 ms in all, every gap a tenth of one.
    let (endpoint, _) = concurrent_server(|_, mut reader| {
        let head = request_head(&mut reader);
        assert!(head.target.contains("list-type=2"), "{}", head.target);
        let xml = listing();
        let mut stream = reader.into_inner();
        trickle(
            &mut stream,
            &listing_head(xml.len()),
            xml.as_bytes(),
            32,
            Duration::from_millis(60),
        );
    });
    let idle = Duration::from_millis(600);
    let (listed, took) = bounded("a slow listing", Duration::from_secs(30), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(idle)
                .retry(RetryPolicy::NONE),
        );
        let start = Instant::now();
        let listed = store.list(&KeyPrefix::new("segments/").unwrap());
        (listed, start.elapsed())
    });
    let names: Vec<String> = listed
        .unwrap()
        .into_iter()
        .map(|meta| meta.key.as_str().to_owned())
        .collect();
    assert_eq!(
        names,
        ["segments/a.seg", "segments/b.seg", "segments/c.seg"]
    );
    assert!(took > idle * 2, "{took:?}: not past two idle timeouts");
}

#[test]
fn an_upload_answered_within_one_idle_timeout_of_its_last_piece_succeeds() {
    // SPEC §10.1.2: after the last piece is taken, the answer must begin within one idle timeout; a tenth of one is
    // fine.
    let (endpoint, _) = concurrent_server(|_, mut reader| {
        let head = request_head(&mut reader);
        drain(&mut reader, head.length);
        thread::sleep(Duration::from_millis(60));
        reader
            .into_inner()
            .write_all(ok_head(0).as_bytes())
            .unwrap();
    });
    bounded(
        "a late answer to a put",
        Duration::from_secs(30),
        move || {
            open_store(
                &endpoint,
                CloudOptions::new()
                    .idle_timeout(Duration::from_millis(600))
                    .retry(RetryPolicy::NONE),
            )
            .put(&key(), Bytes::from(vec![3u8; 100 * 1024]))
        },
    )
    .unwrap();
}

/// Asserts that `call` against `endpoint` fails `Transient`, no sooner than `idle`.
fn assert_stalled(what: &'static str, endpoint: String, idle: Duration, call: Call) {
    let (out, took) = bounded(what, Duration::from_secs(60), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(idle)
                .retry(RetryPolicy::NONE),
        );
        timed(&store, call)
    });
    assert_eq!(out, Err(ErrorKind::Transient), "{what}");
    assert!(took >= idle, "{what}: {took:?}");
}

#[test]
fn a_ranged_download_that_stalls_mid_body_fails_transient() {
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        request_head(&mut reader);
        let mut stream = reader.into_inner();
        stream
            .write_all(ranged_head(0..10, 100).as_bytes())
            .unwrap();
        stream.write_all(&[1; 4]).unwrap();
        stream.flush().unwrap();
        gate.wait();
    });
    assert_stalled(
        "a stalled ranged download",
        endpoint,
        Duration::from_millis(300),
        |s| s.get_range(&key(), 0..10).map(drop),
    );
}

#[test]
fn a_listing_that_stalls_mid_body_fails_transient() {
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        request_head(&mut reader);
        let xml = listing();
        let mut stream = reader.into_inner();
        stream
            .write_all(listing_head(xml.len()).as_bytes())
            .unwrap();
        stream.write_all(&xml.as_bytes()[..xml.len() / 2]).unwrap();
        stream.flush().unwrap();
        gate.wait();
    });
    assert_stalled(
        "a stalled listing",
        endpoint,
        Duration::from_millis(300),
        |s| s.list(&KeyPrefix::new("segments/").unwrap()).map(drop),
    );
}

#[test]
fn a_conditional_create_whose_upload_stalls_fails_transient() {
    // The commit primitive's upload, as `put`'s in `an_upload_that_stalls_fails_after_the_idle_timeout`: the server
    // takes 1 MiB and stops reading, so the client's buffers fill and no piece is taken.
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        let head = request_head(&mut reader);
        assert_eq!(head.method, "PUT");
        drain(&mut reader, 1024 * 1024);
        gate.wait();
    });
    assert_stalled(
        "a stalled conditional create",
        endpoint,
        Duration::from_millis(500),
        |s| {
            s.put_if_absent(&key(), Bytes::from(vec![9u8; BIG]))
                .map(drop)
        },
    );
}

/// `len` bytes that tell where in an upload each one sits (a retry that resumed mid-way, or sent a piece twice, would
/// not match).
fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect()
}

#[test]
fn a_stalled_upload_is_retried_from_its_start_on_a_new_connection_and_the_stalled_one_is_closed() {
    // SPEC §10.1.2: "A timeout closes the connection; the attempt is `Transient` and the policy retries it, an upload
    // from its start." The first connection takes 1 MiB and stalls; the retry must arrive on a second connection with
    // the whole body from byte 0, and the first must be closed by the client.
    let retried = Gate::default();
    let _open = OpenOnDrop(retried.clone());
    // Made once, before any timing starts: building 32 MiB byte by byte in a debug build takes longer than the idle
    // timeout, so the server answers first and compares after.
    let upload = Bytes::from(pattern(BIG));
    let expected = upload.clone();
    let (first_tx, first_rx) = mpsc::channel::<usize>();
    let (second_tx, second_rx) = mpsc::channel::<(usize, bool)>();
    let (first_tx, second_tx) = (Mutex::new(first_tx), Mutex::new(second_tx));
    let (endpoint, accepted) = concurrent_server(move |n, mut reader| {
        let head = request_head(&mut reader);
        if n == 0 {
            drain(&mut reader, 1024 * 1024);
            retried.wait();
            read_to_close(&mut reader);
            first_tx.lock().unwrap().send(head.length).unwrap();
        } else {
            retried.open();
            let mut body = vec![0; head.length];
            reader.read_exact(&mut body).unwrap();
            reader.get_mut().write_all(ok_head(0).as_bytes()).unwrap();
            let whole = body == expected;
            second_tx
                .lock()
                .unwrap()
                .send((head.length, whole))
                .unwrap();
        }
    });
    let policy = RetryPolicy {
        max_attempts: 2,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(1),
    };
    let (out, first) = bounded("a retried upload", Duration::from_secs(60), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(Duration::from_secs(1))
                .retry(policy)
                .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH))),
        );
        let out = store.put(&key(), upload);
        // Waited for while the store, and its connection pool, are alive: dropping the store would close every
        // connection whatever the idle timeout did (SPEC §10.1.2: a timeout closes the connection).
        let first = first_rx.recv_timeout(Duration::from_secs(30));
        drop(store);
        (out, first)
    });
    out.unwrap();
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        2,
        "one retry, on a new connection"
    );
    let (length, whole) = second_rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(length, BIG);
    assert!(whole, "the retry sent the upload from its start, whole");
    let first = first
        .expect("the connection the idle timeout ended was not closed while the store was alive");
    assert_eq!(first, BIG);
}

#[test]
fn a_stalled_download_is_retried_on_a_new_connection_and_the_stalled_one_is_closed() {
    let retried = Gate::default();
    let _open = OpenOnDrop(retried.clone());
    let (closed_tx, closed_rx) = mpsc::channel::<()>();
    let closed_tx = Mutex::new(closed_tx);
    let body: Vec<u8> = (0..40u8).collect();
    let sent = body.clone();
    let (endpoint, accepted) = concurrent_server(move |n, mut reader| {
        request_head(&mut reader);
        if n == 0 {
            {
                let stream = reader.get_mut();
                stream.write_all(ok_head(40).as_bytes()).unwrap();
                stream.write_all(&sent[..4]).unwrap();
                stream.flush().unwrap();
            }
            retried.wait();
            read_to_close(&mut reader);
            closed_tx.lock().unwrap().send(()).unwrap();
        } else {
            retried.open();
            let mut stream = reader.into_inner();
            stream.write_all(ok_head(40).as_bytes()).unwrap();
            stream.write_all(&sent).unwrap();
        }
    });
    let policy = RetryPolicy {
        max_attempts: 2,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(1),
    };
    let (got, closed) = bounded("a retried download", Duration::from_secs(60), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(Duration::from_millis(600))
                .retry(policy)
                .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH))),
        );
        let got = store.get(&key());
        // While the store is alive, as for the upload above.
        let closed = closed_rx.recv_timeout(Duration::from_secs(30));
        drop(store);
        (got, closed)
    });
    assert_eq!(got.unwrap(), Bytes::from(body));
    assert_eq!(accepted.load(Ordering::SeqCst), 2);
    closed.expect("the connection the idle timeout ended was not closed while the store was alive");
}

/// A server that takes an upload slowly, `per_read` bytes then `gap`, until only `fast_tail` bytes are left, which it
/// takes at once (so the client's and the kernel's buffers, which SPEC §10.1.2 says must drain within one idle timeout
/// after the last piece, drain at once); then answers 200. Sends how many bytes it read and whether each was `byte`.
fn slow_reader(
    per_read: usize,
    gap: Duration,
    fast_tail: usize,
    byte: u8,
) -> (String, mpsc::Receiver<(usize, bool)>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        let length = request_head(&mut reader).length;
        let slow_until = length.saturating_sub(fast_tail);
        let (mut chunk, want) = (vec![0; per_read], vec![byte; per_read]);
        let (mut read, mut same) = (0, true);
        while read < length {
            let n = (length - read).min(per_read);
            if reader.read_exact(&mut chunk[..n]).is_err() {
                break;
            }
            // A slice comparison (a memcmp), so a debug build keeps up with the fast tail.
            same &= chunk[..n] == want[..n];
            read += n;
            if read < slow_until {
                thread::sleep(gap);
            }
        }
        tx.lock().unwrap().send((read, same)).unwrap();
        drop(reader.into_inner().write_all(ok_head(0).as_bytes()));
    });
    (endpoint, rx)
}

#[test]
fn an_upload_lasting_five_idle_timeouts_succeeds_while_it_moves() {
    // The old client's read timeout ran from a request's start to its response headers (30 s, the whole upload
    // included). Scaled down: an idle timeout of 1 s and an upload of at least 6.36 s (159 sleeps of 40 ms before the
    // fast tail), with a piece taken every 40 ms or so throughout (SPEC §10.1.2: no limit on a whole request). Each
    // gap is a 25th of the idle timeout: a loaded macOS runner stretched 15 ms sleeps to about 100 ms, and an idle
    // timeout of 250 ms failed there once one gap passed it.
    const SIZE: usize = 56 * 1024 * 1024;
    let (endpoint, report) =
        slow_reader(256 * 1024, Duration::from_millis(40), 16 * 1024 * 1024, 5);
    let idle = Duration::from_secs(1);
    let (out, took) = bounded("a long upload", Duration::from_secs(120), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(idle)
                .retry(RetryPolicy::NONE),
        );
        let start = Instant::now();
        let out = store.put(&key(), Bytes::from(vec![5u8; SIZE]));
        (out, start.elapsed())
    });
    out.unwrap();
    assert_eq!(
        report.recv_timeout(Duration::from_secs(30)).unwrap(),
        (SIZE, true)
    );
    assert!(
        took > idle * 5,
        "the upload took {took:?}: not past five idle timeouts, so it proves little"
    );
    println!("an upload of {SIZE} bytes took {took:?} under an idle timeout of {idle:?}");
}

/// The same at the default idle timeout (30 s): an upload of about 40 s, longer than the old fixed limit, with a piece
/// taken every 100 ms. 40 s of wall time, so behind `slow`.
#[cfg(feature = "slow")]
#[test]
fn an_upload_longer_than_the_default_idle_timeout_succeeds_while_it_moves() {
    const SIZE: usize = 33 * 1024 * 1024;
    let (endpoint, report) = slow_reader(64 * 1024, Duration::from_millis(100), 8 * 1024 * 1024, 6);
    let (out, took) = bounded("a 40 s upload", Duration::from_secs(300), move || {
        // The default idle timeout: the option is not set.
        let store = open_store(&endpoint, CloudOptions::new().retry(RetryPolicy::NONE));
        let start = Instant::now();
        let out = store.put(&key(), Bytes::from(vec![6u8; SIZE]));
        (out, start.elapsed())
    });
    out.unwrap();
    assert_eq!(
        report.recv_timeout(Duration::from_secs(30)).unwrap(),
        (SIZE, true)
    );
    assert!(took > Duration::from_secs(31), "{took:?}");
    println!("an upload of {SIZE} bytes took {took:?} under the default idle timeout");
}

/// A server answering every request with 503 once it has read the request whole (so the answer is never lost to a
/// reset), counting them.
fn counting_503() -> (String, Arc<AtomicUsize>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&requests);
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        let head = request_head(&mut reader);
        drain(&mut reader, head.length);
        count.fetch_add(1, Ordering::SeqCst);
        drop(reader.into_inner().write_all(
            b"HTTP/1.1 503 Slow Down\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ));
    });
    (endpoint, requests)
}

#[test]
fn the_request_budget_bounds_each_call_of_every_kind_not_the_store() {
    // SPEC §10.1: the budget runs from a call's start. Each call gets the whole of it, however much of the clock the
    // store's earlier calls used: a store-wide budget would leave the later calls one attempt each. Delays of at most
    // 100 ms in a budget of 250 ms fit two retries at least; 50 attempts never fit.
    let policy = RetryPolicy {
        max_attempts: 50,
        base_delay: Duration::from_millis(100),
        max_delay: Duration::from_millis(100),
    };
    let budget = Duration::from_millis(250);
    let (endpoint, requests) = counting_503();
    let clock = Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH));
    let on = Arc::clone(&clock);
    let rows = bounded("budgeted calls", Duration::from_secs(60), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(Duration::from_secs(5))
                .retry(policy)
                .request_budget(budget)
                .clock(on.clone()),
        );
        let mut rows = Vec::new();
        for (name, _, call) in calls() {
            for round in 0..2 {
                let before = requests.load(Ordering::SeqCst);
                let start = on.monotonic();
                let kind = call(&store).map_err(|err| err.kind());
                let made = requests.load(Ordering::SeqCst) - before;
                rows.push((
                    name,
                    round,
                    kind,
                    made,
                    on.monotonic().checked_sub(start).unwrap(),
                ));
                // Far past any budget that ran from the store's open or its first call.
                on.advance(Duration::from_secs(10));
            }
        }
        rows
    });
    for (name, round, kind, made, spent) in rows {
        assert_eq!(kind, Err(ErrorKind::Transient), "{name} #{round}");
        assert!(
            (3..50).contains(&made),
            "{name} #{round}: {made} attempts in a budget of {budget:?}"
        );
        assert!(spent <= budget, "{name} #{round}: {spent:?} of waits");
    }
    assert!(clock.monotonic() > Duration::from_secs(100));
}

#[test]
fn a_call_that_would_retry_503_forever_ends_at_its_budget() {
    // A policy with no practical attempt limit: only the budget ends the call, with the last `Transient` error.
    let forever = RetryPolicy {
        max_attempts: u32::MAX,
        base_delay: Duration::from_millis(50),
        max_delay: Duration::from_millis(50),
    };
    let budget = Duration::from_secs(1);

    // On a manual clock: the waits fill the budget to within one delay, and never past it.
    let (endpoint, requests) = counting_503();
    let clock = Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH));
    let on = Arc::clone(&clock);
    let capture = common::capture::Capture::default();
    let lines = capture.clone();
    let err = bounded(
        "a forever retry, manual clock",
        Duration::from_secs(60),
        move || {
            let store = open_store(
                &endpoint,
                CloudOptions::new()
                    .retry(forever)
                    .request_budget(budget)
                    .clock(on),
            );
            lines.during(|| store.get(&key())).unwrap_err()
        },
    );
    assert_eq!(err.kind(), ErrorKind::Transient, "{err}");
    let spent = clock.monotonic();
    assert!(
        spent <= budget && spent > budget.checked_sub(Duration::from_millis(50)).unwrap(),
        "{spent:?}"
    );
    let made = requests.load(Ordering::SeqCst);
    assert!(
        made > 20,
        "{made} attempts: delays of at most 50 ms fit 20 retries in 1 s"
    );
    // SPEC §10.1: a loop the budget ended is one more `debug` event, naming the call's key.
    let spent_events: Vec<String> = capture
        .texts()
        .into_iter()
        .filter(|text| text.contains("storage request budget spent"))
        .collect();
    assert_eq!(spent_events.len(), 1, "{:?}", capture.texts());
    assert!(
        spent_events[0].contains("segments/c/1.seg"),
        "{spent_events:?}"
    );

    // On the system clock: the call ends no sooner than one delay before the budget, and soon after it.
    let (endpoint, requests) = counting_503();
    let budget = Duration::from_millis(400);
    let forever = RetryPolicy {
        max_delay: Duration::from_millis(20),
        base_delay: Duration::from_millis(20),
        ..forever
    };
    let (err, took) = bounded(
        "a forever retry, system clock",
        Duration::from_secs(60),
        move || {
            let store = open_store(
                &endpoint,
                CloudOptions::new().retry(forever).request_budget(budget),
            );
            let start = Instant::now();
            let err = store.put(&key(), Bytes::from_static(b"data")).unwrap_err();
            (err, start.elapsed())
        },
    );
    assert_eq!(err.kind(), ErrorKind::Transient, "{err}");
    assert!(
        took >= budget.checked_sub(Duration::from_millis(20)).unwrap()
            && took < budget + Duration::from_secs(5),
        "{took:?} for a budget of {budget:?}"
    );
    assert!(requests.load(Ordering::SeqCst) >= 2);
}

#[test]
fn a_budget_never_cuts_an_attempt_and_a_call_lasts_at_most_its_budget_plus_one_attempt() {
    // Attempts that each end at the idle timeout (200 ms), retried at once, in a budget of 500 ms: the attempt that
    // starts before the budget ends runs to its own timeout. So the call lasts past the budget (an attempt ended after
    // it) and under the budget plus one attempt (plus a margin for a slow machine).
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    let (endpoint, accepted) = concurrent_server(move |_, mut reader| {
        request_head(&mut reader);
        gate.wait();
    });
    let idle = Duration::from_millis(200);
    let budget = Duration::from_millis(500);
    let forever = RetryPolicy {
        max_attempts: u32::MAX,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(1),
    };
    let (err, took) = bounded("budgeted timeouts", Duration::from_secs(60), move || {
        let store = open_store(
            &endpoint,
            CloudOptions::new()
                .idle_timeout(idle)
                .retry(forever)
                .request_budget(budget),
        );
        let start = Instant::now();
        let err = store.get(&key()).unwrap_err();
        (err, start.elapsed())
    });
    assert_eq!(err.kind(), ErrorKind::Transient, "{err}");
    assert!(
        took >= budget.checked_sub(Duration::from_millis(1)).unwrap(),
        "{took:?}: the loop stopped before an attempt ended past the budget"
    );
    assert!(
        took < budget + idle + Duration::from_secs(3),
        "{took:?}: past the budget plus one attempt"
    );
    let attempts = accepted.load(Ordering::SeqCst);
    assert!((2..=4).contains(&attempts), "{attempts} attempts");
    // Attempts run one after another and none is cut, so each lasted its whole idle timeout: a budget that cut the
    // last one at the deadline would end sooner than this (a lower bound only, so a slow machine cannot fail it).
    let attempts = u32::try_from(attempts).unwrap();
    assert!(
        took >= (idle * attempts).saturating_sub(Duration::from_millis(attempts.into())),
        "{took:?} for {attempts} attempts of {idle:?}: an attempt was cut"
    );
}

/// A listener whose accept queue is full (it never accepts), so a new connection's SYN is dropped and its connect
/// hangs, and the connections that filled it (kept open while the listener is in use). Linux only: other systems
/// answer a full queue differently.
#[cfg(target_os = "linux")]
fn unconnectable() -> (String, TcpListener, Vec<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let mut held = Vec::new();
    loop {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Ok(stream) => held.push(stream),
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => break,
            Err(err) => panic!("filling the accept queue: {err}"),
        }
        assert!(held.len() < 2048, "the accept queue never filled");
    }
    (format!("http://{addr}"), listener, held)
}

/// The text of an error and its causes.
fn chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut text = err.to_string();
    let mut next = err.source();
    while let Some(cause) = next {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        next = cause.source();
    }
    text
}

#[cfg(target_os = "linux")]
#[test]
fn a_connection_that_does_not_open_fails_transient_at_the_smaller_of_the_connect_and_idle_timeouts()
{
    // SPEC §10.1.2: a connection must be open within the connect timeout, and never later than the idle timeout.
    let (endpoint, _listener, _held) = unconnectable();
    for (connect, idle, bound) in [
        // The connect timeout is the smaller.
        (
            Duration::from_millis(200),
            Duration::from_secs(60),
            Duration::from_millis(200),
        ),
        // The idle timeout is the smaller: a connect timeout of 60 s does not hold the call that long.
        (
            Duration::from_secs(60),
            Duration::from_millis(300),
            Duration::from_millis(300),
        ),
    ] {
        let endpoint = endpoint.clone();
        let (err, took) = bounded("a connect that hangs", Duration::from_secs(50), move || {
            let store = open_store(
                &endpoint,
                CloudOptions::new()
                    .connect_timeout(connect)
                    .idle_timeout(idle)
                    .retry(RetryPolicy::NONE),
            );
            let start = Instant::now();
            let err = store.get(&key()).unwrap_err();
            (err, start.elapsed())
        });
        assert_eq!(
            err.kind(),
            ErrorKind::Transient,
            "{connect:?}/{idle:?}: {err}"
        );
        assert!(
            took >= bound && took < bound + Duration::from_secs(10),
            "{connect:?}/{idle:?}: {took:?}"
        );
        // The client's connect timeout is the smaller of the two, so with the idle timeout the smaller both end at once
        // and either may answer first.
        let text = chain(&err);
        assert!(
            text.contains("timed out")
                || (idle < connect && text.contains("no progress within the idle timeout")),
            "{text}"
        );
    }
}

/// Asserts that a `get` through a store opened with `options` on `endpoint` fails `Transient`, timed out, between
/// `connect` and a generous margin after it, while the idle timeout is a minute.
fn assert_connect_timeout(what: &'static str, endpoint: String, options: CloudOptions) {
    let connect = Duration::from_millis(300);
    let (err, took) = bounded(what, Duration::from_secs(50), move || {
        let store = open_store(
            &endpoint,
            options
                .connect_timeout(connect)
                .idle_timeout(Duration::from_secs(60))
                .retry(RetryPolicy::NONE),
        );
        let start = Instant::now();
        let err = store.get(&key()).unwrap_err();
        (err, start.elapsed())
    });
    assert_eq!(err.kind(), ErrorKind::Transient, "{what}: {err}");
    assert!(
        took >= connect && took < connect + Duration::from_secs(10),
        "{what}: {took:?}"
    );
    let text = chain(&err);
    assert!(text.contains("timed out"), "{what}: {text}");
}

#[test]
fn a_tls_handshake_that_never_completes_fails_at_the_connect_timeout() {
    // SPEC §10.1.2: the connect timeout covers the TLS handshake. The server takes the TCP connection and the
    // ClientHello and never answers it (no certificate is involved: the handshake never gets that far).
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    let (endpoint, accepted) = concurrent_server(move |_, mut reader| {
        let mut hello = [0; 5];
        drop(reader.read_exact(&mut hello));
        gate.wait();
    });
    let endpoint = endpoint.replacen("http://", "https://", 1);
    assert_connect_timeout("a TLS handshake", endpoint, CloudOptions::new());
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
}

#[test]
fn a_proxy_tunnel_that_never_opens_fails_at_the_connect_timeout() {
    // SPEC §10.1.2: the connect timeout covers the proxy tunnel. The proxy takes the CONNECT and never answers it; the
    // endpoint's name is resolved by the proxy, never here.
    let gate = Gate::default();
    let _open = OpenOnDrop(gate.clone());
    let connects = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&connects);
    let (proxy, _) = concurrent_server(move |_, mut reader| {
        let head = request_head(&mut reader);
        log.lock()
            .unwrap()
            .push(format!("{} {}", head.method, head.target));
        gate.wait();
    });
    assert_connect_timeout(
        "a proxy tunnel",
        "https://s3.storage.test".to_owned(),
        CloudOptions::new().proxy(Proxy::url(proxy)),
    );
    assert_eq!(
        *connects.lock().unwrap(),
        ["CONNECT s3.storage.test:443"],
        "the store went through the proxy"
    );
}

#[test]
fn a_ranged_get_and_the_size_request_after_it_share_one_budget() {
    // SPEC §10.1: one deadline per call, shared by every retry loop it runs, "a `get_range` that also asks the
    // object's size" included. The ranged GET is answered 503 twice, then 416 (a range the store refuses), so the
    // store asks the size; the HEAD is answered 503 for ever. On a manual clock the waits of both loops together stay
    // within the budget; a fresh deadline for the HEAD would let them run past it.
    let (gets, heads) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (got, headed) = (Arc::clone(&gets), Arc::clone(&heads));
    let (endpoint, _) = concurrent_server(move |_, mut reader| {
        let head = request_head(&mut reader);
        let answer: &[u8] = if head.method == "HEAD" {
            headed.fetch_add(1, Ordering::SeqCst);
            b"HTTP/1.1 503 Slow Down\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        } else if got.fetch_add(1, Ordering::SeqCst) < 2 {
            b"HTTP/1.1 503 Slow Down\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        } else {
            b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        };
        drop(reader.into_inner().write_all(answer));
    });
    let budget = Duration::from_millis(250);
    let policy = RetryPolicy {
        max_attempts: 50,
        base_delay: Duration::from_millis(100),
        max_delay: Duration::from_millis(100),
    };
    let clock = Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH));
    let on = Arc::clone(&clock);
    let err = bounded(
        "a budgeted ranged get",
        Duration::from_secs(60),
        move || {
            open_store(
                &endpoint,
                CloudOptions::new()
                    .retry(policy)
                    .request_budget(budget)
                    .clock(on),
            )
            .get_range(&key(), 10..20)
            .unwrap_err()
        },
    );
    // The size could not be read, so the refused range's own error stands.
    assert_eq!(err.kind(), ErrorKind::Io, "{err}");
    assert_eq!(gets.load(Ordering::SeqCst), 3);
    println!(
        "3 GETs and {} HEADs in {:?} of waits (budget {budget:?})",
        heads.load(Ordering::SeqCst),
        clock.monotonic()
    );
    assert!(heads.load(Ordering::SeqCst) >= 1);
    assert!(
        clock.monotonic() <= budget,
        "{:?} of waits in a budget of {budget:?}",
        clock.monotonic()
    );
}

#[test]
fn a_budget_whose_deadline_the_clock_cannot_represent_is_unset() {
    // SPEC §10.1: such a budget counts as unset, so `max_attempts` is the bound (never "already spent", which would
    // leave one attempt).
    let (endpoint, requests) = counting_503();
    let clock = Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH));
    clock.advance(Duration::from_secs(1));
    let policy = RetryPolicy {
        max_attempts: 4,
        base_delay: Duration::from_millis(10),
        max_delay: Duration::from_millis(10),
    };
    let kind = bounded(
        "an unrepresentable budget",
        Duration::from_secs(60),
        move || {
            open_store(
                &endpoint,
                CloudOptions::new()
                    .retry(policy)
                    .request_budget(Duration::MAX)
                    .clock(clock),
            )
            .get(&key())
            .unwrap_err()
            .kind()
        },
    );
    assert_eq!(kind, ErrorKind::Transient);
    assert_eq!(requests.load(Ordering::SeqCst), 4);
}
