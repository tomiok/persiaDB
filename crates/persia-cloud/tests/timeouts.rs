//! The timeouts and the request budget of SPEC §10.1.2 and §10.1 (ROADMAP 12.1.5), against scripted HTTP/1.1 servers
//! written on raw sockets: a server that never answers, a download and an upload that keep moving past the idle
//! timeout, ones that stall, a response that does not parse, and a store whose retries a budget ends.
//!
//! The idle timeouts here are short (hundreds of milliseconds) so a test finishes in a few seconds; `bounded` is a hang
//! detector, never a pacing device. `TCP_USER_TIMEOUT` is off in these stores, so a stalled upload proves the idle
//! timeout fired and not the kernel.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use persia_cloud::{CloudOptions, CloudStorage, Environment, OpenError};
use persia_storage::retry::{ManualClock, RetryPolicy};
use persia_storage::{CloudUrl, ErrorKind, Key, Storage};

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
    let released = Arc::new(std::sync::Mutex::new(released));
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
    // 40 bytes, 4 every 100 ms: about 1 s in all, over three idle timeouts of 300 ms (SPEC §10.1.2: no limit on a whole
    // request).
    let (endpoint, _release, _) = server(|mut reader, _| {
        read_head(&mut reader);
        let mut stream = reader.into_inner();
        stream.write_all(ok_head(40).as_bytes()).unwrap();
        for i in 0..10u8 {
            thread::sleep(Duration::from_millis(100));
            stream.write_all(&[i; 4]).unwrap();
            stream.flush().unwrap();
        }
    });
    let got = bounded("a slow download", Duration::from_secs(30), move || {
        store(&endpoint, Duration::from_millis(300)).get(&key())
    })
    .unwrap();
    let want: Vec<u8> = (0..10u8).flat_map(|i| [i; 4]).collect();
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
    // The server reads 256 KiB every 15 ms: about 2 s for 32 MiB, twice the idle timeout. reqwest's read timeout,
    // which ran from the request's start to its response headers, failed every such upload (SPEC §10.1.2 before
    // ROADMAP 12.1.5).
    let (endpoint, _release, _) = server(|mut reader, _| {
        let length = read_head(&mut reader);
        let mut chunk = vec![0; 256 * 1024];
        let mut left = length;
        while left > 0 {
            let n = left.min(chunk.len());
            reader.read_exact(&mut chunk[..n]).unwrap();
            left -= n;
            thread::sleep(Duration::from_millis(15));
        }
        let mut stream = reader.into_inner();
        stream.write_all(ok_head(0).as_bytes()).unwrap();
    });
    let (out, took) = bounded("a slow upload", Duration::from_secs(60), move || {
        let store = store(&endpoint, Duration::from_secs(1));
        let start = Instant::now();
        let out = store.put(&key(), Bytes::from(vec![9u8; BIG]));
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
