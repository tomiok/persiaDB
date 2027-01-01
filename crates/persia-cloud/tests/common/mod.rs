//! Shared harness of the system tests of `persia-cloud` (ROADMAP 12.1.1): a seeded RNG, a hang detector, a counter of
//! the store's named threads, a scripted HTTP/1.1 server that keeps connections alive, and `MiniS3`, a small in-process
//! S3 (objects, conditional create, ranges, paginated listing) with seeded fault injection. No emulator (ROADMAP
//! 12.2.4), no runtime: every server is std threads.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    // Harness helpers fail the test by panicking (the in-tests allowances cover only `#[test]` functions).
    clippy::panic,
    clippy::expect_used,
    clippy::cast_possible_truncation
)]

pub mod capture;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime};

use persia_cloud::{CloudOptions, CloudStorage, Environment};
use persia_storage::CloudUrl;
use persia_storage::retry::{ManualClock, RetryPolicy};

/// An endpoint whose connections are refused: nothing listens on TCP port 1 of the loopback address, and no test is
/// ever given it, since a bind to port 0 takes an ephemeral port. A port that a listener bound and gave back is not
/// such an endpoint: the tests of one binary run in parallel, and another test's server can be given the freed port
/// (ROADMAP 12.1.36).
pub const REFUSED_ENDPOINT: &str = "http://127.0.0.1:1";

/// The seed of a test: `PERSIA_TEST_SEED` when set (to replay a failure), `default` otherwise. Printed either way.
pub fn seed(test: &str, default: u64) -> u64 {
    let seed = std::env::var("PERSIA_TEST_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default);
    println!("{test}: seed {seed} (replay with PERSIA_TEST_SEED={seed})");
    seed
}

/// `SplitMix64`: small, seeded, reproducible.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (`n > 0`; the modulo bias is irrelevant here).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn index(&mut self, n: usize) -> usize {
        usize::try_from(self.below(n as u64)).unwrap()
    }

    /// True with probability `percent` / 100.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u64() as u8).collect()
    }
}

/// Runs `f` on its own thread and returns its output, or panics if it has not finished within `limit`: a hang
/// detector, never a pacing device (the bound is generous; a passing run never waits for it).
pub fn bounded<T: Send + 'static>(
    what: &str,
    limit: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("bounded".to_owned())
        .spawn(move || {
            let out = f();
            drop(tx.send(out));
        })
        .unwrap();
    match rx.recv_timeout(limit) {
        Ok(out) => {
            worker.join().unwrap();
            out
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            // The closure panicked: surface its panic.
            match worker.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => panic!("{what}: finished without a result"),
            }
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            panic!("HANG: {what} did not finish within {limit:?}")
        }
    }
}

/// The names (`comm`, at most 15 bytes) of this process's threads.
pub fn thread_names() -> Vec<String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir("/proc/self/task").unwrap() {
        let Ok(entry) = entry else { continue };
        // A thread that ended between the listing and the read is simply gone.
        if let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) {
            names.push(comm.trim_end().to_owned());
        }
    }
    names
}

/// How many of this process's threads are a store's: `persia-cloud-io` and `persia-cloud-blocking` (whose `comm` is
/// cut to `persia-cloud-bl`).
pub fn store_threads() -> usize {
    thread_names()
        .iter()
        .filter(|name| name.starts_with("persia-cloud"))
        .count()
}

/// Waits until no store thread is listed in `/proc/self/task`, and returns how long that took; panics with the names
/// left after `limit`. A joined thread can stay listed for a moment: `pthread_join` returns when the kernel clears the
/// thread's id, which happens during its exit, before the task is released. So a count right after a drop can be 1
/// under load although the thread has ended; a thread actually left behind (a drop past its 5 s bound) is still
/// listed when `limit` passes. A hang detector, not pacing: a passing run returns as soon as the list is clean.
pub fn wait_no_store_threads(limit: Duration) -> Duration {
    let start = std::time::Instant::now();
    loop {
        if store_threads() == 0 {
            return start.elapsed();
        }
        if start.elapsed() > limit {
            let left: Vec<String> = thread_names()
                .into_iter()
                .filter(|name| name.starts_with("persia-cloud"))
                .collect();
            panic!("store threads still listed {limit:?} after their store was dropped: {left:?}");
        }
        thread::yield_now();
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The scripted HTTP/1.1 server.

/// A request as the server read it.
#[derive(Debug, Clone)]
pub struct Request {
    /// The connection it came on (0 for the first accepted).
    pub conn: usize,
    /// Its position on that connection (0 for the first).
    pub nth: usize,
    /// Its position among all the server's requests.
    pub seq: usize,
    pub method: String,
    /// The request target: path and query.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The path, percent-decoded, without the query.
    pub fn path(&self) -> String {
        let raw = self.target.split('?').next().unwrap_or_default();
        percent_decode(raw)
    }

    /// The query's pairs, percent-decoded, a `+` being a space.
    pub fn query(&self) -> Vec<(String, String)> {
        let Some((_, query)) = self.target.split_once('?') else {
            return Vec::new();
        };
        query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                let decoded = |text: &str| percent_decode(&text.replace('+', " "));
                (decoded(k), decoded(v))
            })
            .collect()
    }

    pub fn query_value(&self, name: &str) -> Option<String> {
        self.query()
            .into_iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }
}

/// What the log keeps of a request (not its body, which may be several MiB: only its length).
#[derive(Debug, Clone)]
pub struct Seen {
    pub conn: usize,
    pub nth: usize,
    pub method: String,
    pub target: String,
    pub body_len: usize,
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap()
}

/// A response.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// A HEAD answer: `Content-Length` is `body.len()`, the body is not sent.
    pub head: bool,
    /// Sends `Connection: close` (and closes after it).
    pub close: bool,
}

impl Response {
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            head: false,
            close: false,
        }
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_owned(), value.into()));
        self
    }

    /// The answer to a HEAD of an object of `size` bytes.
    pub fn head(size: usize) -> Self {
        let mut r = Self::new(200).body(vec![0; size]);
        r.head = true;
        r
    }

    pub fn with_close(mut self) -> Self {
        self.close = true;
        self
    }

    fn write_to(&self, stream: &mut TcpStream) -> std::io::Result<()> {
        self.write_head_and_body(stream, self.body.len())
    }

    /// The answer with a `Content-Length` of `length`, whatever the body's is.
    fn write_head_and_body(&self, stream: &mut TcpStream, length: usize) -> std::io::Result<()> {
        let mut out = format!("HTTP/1.1 {} X\r\nContent-Length: {length}\r\n", self.status);
        let has = |name: &str| {
            self.headers
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(name))
        };
        if !has("etag") {
            out.push_str("ETag: \"e1\"\r\n");
        }
        if !has("last-modified") {
            out.push_str("Last-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\n");
        }
        for (name, value) in &self.headers {
            write!(out, "{name}: {value}\r\n").unwrap();
        }
        if self.close {
            out.push_str("Connection: close\r\n");
        }
        out.push_str("\r\n");
        stream.write_all(out.as_bytes())?;
        if !self.head {
            stream.write_all(&self.body)?;
        }
        stream.flush()
    }
}

/// What the server does with a request it has read.
#[derive(Debug, Clone)]
pub enum Reply {
    /// Answers, and keeps the connection unless the response or the request says `Connection: close`.
    Respond(Response),
    /// Answers without `Connection: close` (the client may reuse the connection), then closes it at once.
    RespondThenClose(Response),
    /// Sends the answer without its last bytes, this many of them, then closes the connection.
    CutOff(Response, usize),
    /// Closes the connection without answering: the request was read (and may have been applied).
    Drop,
}

type Handler = dyn Fn(&Request) -> Reply + Send + Sync;

/// A scripted HTTP/1.1 server on localhost: one thread per connection, any number of requests per connection.
pub struct Server {
    pub endpoint: String,
    addr: SocketAddr,
    log: Arc<Mutex<Vec<Seen>>>,
    conns: Arc<AtomicUsize>,
    closed: Mutex<mpsc::Receiver<usize>>,
    client_closes: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Server {
    pub fn start(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let conns = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let seq = Arc::new(AtomicUsize::new(0));
        let (closed_tx, closed_rx) = mpsc::channel();
        let handler: Arc<Handler> = Arc::new(handler);
        let client_closes = Arc::new(AtomicUsize::new(0));
        let (log2, conns2, stop2, eofs) = (
            Arc::clone(&log),
            Arc::clone(&conns),
            Arc::clone(&stop),
            Arc::clone(&client_closes),
        );
        thread::Builder::new()
            .name("srv-accept".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop2.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(stream) = stream else { continue };
                    let conn = conns2.fetch_add(1, Ordering::SeqCst);
                    let (handler, log, seq, closed, eofs) = (
                        Arc::clone(&handler),
                        Arc::clone(&log2),
                        Arc::clone(&seq),
                        closed_tx.clone(),
                        Arc::clone(&eofs),
                    );
                    thread::Builder::new()
                        .name("srv-conn".to_owned())
                        .spawn(move || serve(stream, conn, &*handler, &log, &seq, &closed, &eofs))
                        .unwrap();
                }
            })
            .unwrap();
        Self {
            endpoint: format!("http://{addr}"),
            addr,
            log,
            conns,
            closed: Mutex::new(closed_rx),
            client_closes,
            stop,
        }
    }

    /// The endpoint with `localhost` for the address: the client then resolves the name (on the runtime's blocking
    /// pool) instead of connecting to a literal.
    pub fn localhost_endpoint(&self) -> String {
        format!("http://localhost:{}", self.addr.port())
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.log.lock().unwrap().clone()
    }

    /// Connections the client closed (or reset) so far.
    pub fn client_closes(&self) -> usize {
        self.client_closes.load(Ordering::SeqCst)
    }

    /// Connections accepted so far.
    pub fn connections(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }

    /// Waits (bounded, as a hang detector) until the server has closed a connection on its own (`RespondThenClose`,
    /// `Drop`), and returns which.
    pub fn wait_server_close(&self) -> usize {
        self.closed
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(60))
            .expect("HANG: the server closed no connection within 60 s")
    }

    /// A store on this server: S3 path-style under `s3://bucket/apps`, unsigned, plain HTTP, conditional create
    /// claimed, the retry policy's sleeps on a manual clock (so no test waits), jitter seeded.
    pub fn store(&self, retry: RetryPolicy, seed: u64) -> CloudStorage {
        store_at(&self.endpoint, retry, seed)
    }
}

pub fn store_at(endpoint: &str, retry: RetryPolicy, seed: u64) -> CloudStorage {
    let url = CloudUrl::parse("s3://bucket/apps").unwrap();
    // No variable of the process reaches the store: its proxies and credentials are the test's own.
    let options = CloudOptions::new()
        .environment(Environment::empty())
        .endpoint(endpoint.to_owned())
        .allow_http(true)
        .skip_signature(true)
        .conditional_put(true)
        .compare_and_swap(true)
        .retry(retry)
        .clock(Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH)))
        .jitter_seed(seed);
    CloudStorage::open(&url, options).unwrap()
}

impl Drop for Server {
    fn drop(&mut self) {
        // Unblocks the accept loop so its thread ends; connection threads end when their client closes.
        self.stop.store(true, Ordering::SeqCst);
        drop(TcpStream::connect(self.addr));
    }
}

fn serve(
    stream: TcpStream,
    conn: usize,
    handler: &Handler,
    log: &Mutex<Vec<Seen>>,
    seq: &AtomicUsize,
    closed: &mpsc::Sender<usize>,
    client_closes: &AtomicUsize,
) {
    // An answer is two writes, its head and its body: without this the second waits for the client's delayed ACK of the
    // first, 40 ms a request.
    stream.set_nodelay(true).unwrap();
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);
    for nth in 0.. {
        let Some(request) = read_request(&mut reader, &mut writer, conn, nth, seq) else {
            // The client closed (or reset) the connection.
            client_closes.fetch_add(1, Ordering::SeqCst);
            return;
        };
        log.lock().unwrap().push(Seen {
            conn,
            nth,
            method: request.method.clone(),
            target: request.target.clone(),
            body_len: request.body.len(),
        });
        let client_close = request
            .header("connection")
            .is_some_and(|v| v.eq_ignore_ascii_case("close"));
        match handler(&request) {
            Reply::Respond(response) => {
                if response.write_to(&mut writer).is_err() {
                    return;
                }
                if response.close || client_close {
                    drop(writer.shutdown(Shutdown::Both));
                    return;
                }
            }
            Reply::RespondThenClose(response) => {
                // A failed write (the client went away) still closes: the notice says the connection is gone.
                let _written = response.write_to(&mut writer);
                drop(writer.shutdown(Shutdown::Both));
                drop(reader);
                drop(writer);
                closed.send(conn).unwrap_or(());
                return;
            }
            Reply::CutOff(mut response, missing) => {
                let whole = response.body.len();
                response.body.truncate(whole - missing);
                let _written = response.write_head_and_body(&mut writer, whole);
                drop(writer.shutdown(Shutdown::Both));
                return;
            }
            Reply::Drop => {
                drop(writer.shutdown(Shutdown::Both));
                drop(reader);
                drop(writer);
                closed.send(conn).unwrap_or(());
                return;
            }
        }
    }
}

fn read_request(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    conn: usize,
    nth: usize,
    seq: &AtomicUsize,
) -> Option<Request> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 {
            return None;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }
    let mut request = Request {
        conn,
        nth,
        seq: seq.fetch_add(1, Ordering::SeqCst),
        method,
        target,
        headers,
        body: Vec::new(),
    };
    if request
        .header("expect")
        .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"))
    {
        writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").ok()?;
    }
    if request
        .header("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        request.body = read_chunked(reader)?;
    } else {
        let length: usize = request
            .header("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        request.body = body;
    }
    Some(request)
}

fn read_chunked(reader: &mut BufReader<TcpStream>) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let mut size = String::new();
        reader.read_line(&mut size).ok()?;
        let size = usize::from_str_radix(size.trim().split(';').next()?, 16).ok()?;
        if size == 0 {
            // Trailers, up to the empty line.
            loop {
                let mut trailer = String::new();
                reader.read_line(&mut trailer).ok()?;
                if trailer.trim_end().is_empty() {
                    return Some(body);
                }
            }
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader.read_exact(&mut body[start..]).ok()?;
        let mut crlf = [0; 2];
        reader.read_exact(&mut crlf).ok()?;
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// MiniS3: a small S3 behind the scripted server.

/// A fault `MiniS3` injects into a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    /// 503 before the request is applied.
    Unavailable,
    /// The connection closes after the request was read and before it is applied.
    DropBeforeApply,
    /// The request is applied, then the connection closes without an answer: the client cannot tell it apart from
    /// `DropBeforeApply`.
    DropAfterApply,
    /// Answered, then the connection closes although the answer let the client keep it.
    CloseAfterAnswer,
}

/// The state and the fault schedule of a `MiniS3`.
pub struct MiniS3 {
    objects: Mutex<BTreeMap<String, Vec<u8>>>,
    faults: Box<dyn Fn(&Request) -> Fault + Send + Sync>,
    page: usize,
    pub injected: Mutex<BTreeMap<String, usize>>,
}

impl MiniS3 {
    /// A server running a `MiniS3` whose listings return `page` entries per page, with `faults` deciding each
    /// request's fault.
    pub fn start(
        page: usize,
        faults: impl Fn(&Request) -> Fault + Send + Sync + 'static,
    ) -> (Server, Arc<Self>) {
        let s3 = Arc::new(Self {
            objects: Mutex::new(BTreeMap::new()),
            faults: Box::new(faults),
            page,
            injected: Mutex::new(BTreeMap::new()),
        });
        let handler = Arc::clone(&s3);
        (Server::start(move |r| handler.handle(r)), s3)
    }

    /// The objects under `s3://bucket/` (full names, the URL's prefix included).
    pub fn objects(&self) -> BTreeMap<String, Vec<u8>> {
        self.objects.lock().unwrap().clone()
    }

    fn handle(&self, request: &Request) -> Reply {
        let fault = (self.faults)(request);
        if fault != Fault::None {
            *self
                .injected
                .lock()
                .unwrap()
                .entry(format!("{fault:?}"))
                .or_default() += 1;
        }
        match fault {
            Fault::Unavailable => return Reply::Respond(Response::new(503)),
            Fault::DropBeforeApply => return Reply::Drop,
            Fault::None | Fault::DropAfterApply | Fault::CloseAfterAnswer => {}
        }
        let response = self.apply(request);
        match fault {
            Fault::DropAfterApply => Reply::Drop,
            Fault::CloseAfterAnswer => Reply::RespondThenClose(response),
            _ => Reply::Respond(response),
        }
    }

    fn apply(&self, request: &Request) -> Response {
        let path = request.path();
        let Some(rest) = path.strip_prefix("/bucket") else {
            return Response::new(404);
        };
        let name = rest.strip_prefix('/').unwrap_or("");
        let mut objects = self.objects.lock().unwrap();
        match (request.method.as_str(), name.is_empty()) {
            ("GET", true) if request.query_value("list-type").as_deref() == Some("2") => {
                Response::new(200)
                    .header("Content-Type", "application/xml")
                    .body(self.list(&objects, request))
            }
            ("GET", false) => match objects.get(name) {
                None => Response::new(404),
                Some(data) => match request.header("range") {
                    None => Response::new(200).body(data.clone()),
                    Some(range) => ranged(data, range),
                },
            },
            ("HEAD", false) => match objects.get(name) {
                None => Response::new(404),
                Some(data) => Response::head(data.len()),
            },
            ("PUT", false) => {
                if request.header("if-none-match") == Some("*") && objects.contains_key(name) {
                    return Response::new(412);
                }
                objects.insert(name.to_owned(), request.body.clone());
                Response::new(200)
            }
            ("DELETE", false) => {
                objects.remove(name);
                Response::new(204)
            }
            _ => Response::new(501),
        }
    }

    /// `ListObjectsV2` with a delimiter, `page` entries (objects and common prefixes, merged in name order) a page,
    /// the continuation token being the last entry of the page before.
    fn list(&self, objects: &BTreeMap<String, Vec<u8>>, request: &Request) -> String {
        let prefix = request.query_value("prefix").unwrap_or_default();
        let delimiter = request.query_value("delimiter");
        let after = request.query_value("continuation-token");
        let mut entries: BTreeMap<String, Option<usize>> = BTreeMap::new();
        for (name, data) in objects.range(prefix.clone()..) {
            let Some(rest) = name.strip_prefix(&prefix) else {
                break;
            };
            match delimiter.as_deref().and_then(|d| rest.find(d)) {
                Some(at) => {
                    entries.insert(format!("{prefix}{}", rest.get(..=at).unwrap()), None);
                }
                None => {
                    entries.insert(name.clone(), Some(data.len()));
                }
            }
        }
        let remaining: Vec<(String, Option<usize>)> = entries
            .into_iter()
            .filter(|(name, _)| after.as_ref().is_none_or(|after| name > after))
            .collect();
        let page = &remaining[..remaining.len().min(self.page)];
        let truncated = remaining.len() > page.len();
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult><Name>bucket</Name>",
        );
        write!(
            xml,
            "<Prefix>{prefix}</Prefix><KeyCount>{}</KeyCount><IsTruncated>{truncated}</IsTruncated>",
            page.len()
        )
        .unwrap();
        if truncated {
            write!(
                xml,
                "<NextContinuationToken>{}</NextContinuationToken>",
                page.last().unwrap().0
            )
            .unwrap();
        }
        for (name, size) in page {
            match size {
                Some(size) => write!(
                    xml,
                    "<Contents><Key>{name}</Key><LastModified>2026-12-23T10:00:00.000Z</LastModified>\
                     <ETag>\"e1\"</ETag><Size>{size}</Size></Contents>"
                ),
                None => write!(
                    xml,
                    "<CommonPrefixes><Prefix>{name}</Prefix></CommonPrefixes>"
                ),
            }
            .unwrap();
        }
        xml.push_str("</ListBucketResult>");
        xml
    }
}

/// A `Range: bytes=a-b` answer over `data`: 206 with what the object has of it, or 416 when it starts past the end.
fn ranged(data: &[u8], range: &str) -> Response {
    let spec = range.strip_prefix("bytes=").unwrap();
    let (a, b) = spec.split_once('-').unwrap();
    let start: usize = a.parse().unwrap();
    let end: usize = b
        .parse::<usize>()
        .unwrap()
        .min(data.len().saturating_sub(1));
    if start >= data.len() {
        return Response::new(416);
    }
    Response::new(206)
        .header(
            "Content-Range",
            format!("bytes {start}-{end}/{}", data.len()),
        )
        .body(data[start..=end].to_vec())
}
