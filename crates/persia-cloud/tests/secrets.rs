//! Secret hygiene of `persia-cloud` (ROADMAP 12.1.3): an explicit credential, a proxy's user information and every
//! value of the store's environment never reach a `Debug`, a `Display`, an error (any `source()` of its chain
//! included) or a `tracing` event (SPEC §10.1.2 "Secrets" and "Errors", §10.1 "Tracing", §10.2 last bullet, §10.3).
//!
//! Invariants under test:
//! 1. `Debug` of `CloudOptions`, `Credentials`, `Environment`, `Proxy`, `CloudStorage` and `OpenError` shows no secret.
//! 2. Every `OpenError` (environment refusals by variable, bad proxies and endpoints, bad GCS keys and files, a bad
//!    Azure key, provider mismatches) names an option or a variable, never a value, in its whole chain.
//! 3. Every storage error from a scripted server that echoes the request (its `Authorization`, its query, the
//!    secrets themselves) in its body, its headers, its reason phrase or a `Location`, and every transport failure
//!    (garbled response, reset, stall past the idle timeout), shows none of it in its whole chain.
//! 4. No `tracing` event of any target and level (spans included, the I/O thread's included: the subscriber is
//!    global) holds a secret, an `Authorization` value or a signed or SAS query, across successes, failures,
//!    retries, the `Unsupported` warning and a `TracedStorage` around the store.
//! 5. A refused `CloudUrl` never quotes its user information or its query (persia-storage).
//!
//! Every value is fake and every fixed one contains `FAKE`, so "no text contains `FAKE`" is the strongest check;
//! the proptest draws its own values (mixed case and digits, no `_`), which no message or variable name contains.
//! No store reads the process environment (each is given an `Environment`) and no request leaves localhost.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines
)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use common::bounded;
use common::capture::Capture;
use persia_cloud::{CloudOptions, CloudStorage, Credentials, Environment, OpenError, Proxy};
use persia_storage::retry::{ManualClock, RetryPolicy};
use persia_storage::{CloudUrl, ErrorKind, Key, KeyPrefix, Storage, TracedStorage};
use proptest::prelude::*;

// ---------------------------------------------------------------------------------------------------------------------
// Fake secrets. Each contains `FAKE`.

const AKID: &str = "FAKE-AKID-7Q";
const AWS_SECRET: &str = "FAKE-SECRET-aws-0123456789";
const SESSION: &str = "FAKE-SESSION-token-55";
/// A SAS token; its signature is percent-encoded on the wire, so `FAKE` is what the checks look for.
const SAS: &str = "sv=2021-08-06&ss=b&srt=co&sp=rl&sig=FAKE-SAS-sig%3D99";
/// Valid base64 (32 characters of its alphabet), so the Azure library accepts it as a key and signs with it.
const AZURE_KEY: &str = "FAKEAZUREACCESSKEY00000000000000";
const AZURE_CLIENT_SECRET: &str = "FAKE-AZ-CLIENT-SECRET-3";
const PROXY_PASSWORD: &str = "FAKE-PROXY-PASSWORD";
const ENV_PROXY_PASSWORD: &str = "FAKE-ENV-PROXY-PW";
const GCS_PRIVATE_KEY: &str = "FAKE-KEY-gcs-private-1";

/// What no text may contain, beside the secrets a test records from the wire.
const FORBIDDEN: &[&str] = &[
    "FAKE",
    "AWS4-HMAC-SHA256",
    "Signature=",
    "SharedKey",
    "sig=",
    "Basic ",
];

// ---------------------------------------------------------------------------------------------------------------------
// Helpers.

/// The binary's one global subscriber: it sees every thread's events, the store's I/O thread included.
fn capture() -> &'static Capture {
    static CAPTURE: OnceLock<Capture> = OnceLock::new();
    CAPTURE.get_or_init(|| {
        let capture = Capture::default();
        tracing::subscriber::set_global_default(capture.clone())
            .expect("the only global subscriber of this binary");
        capture
    })
}

/// The needles of `FORBIDDEN` and `extra` (of at least 4 bytes) that `text` contains.
fn leaks(text: &str, extra: &[String]) -> Vec<String> {
    FORBIDDEN
        .iter()
        .copied()
        .chain(extra.iter().map(String::as_str))
        .filter(|needle| needle.len() >= 4 && text.contains(needle))
        .map(str::to_owned)
        .collect()
}

#[track_caller]
fn assert_clean(what: &str, text: &str, extra: &[String]) {
    let found = leaks(text, extra);
    assert!(found.is_empty(), "{what} leaks {found:?}:\n{text}");
}

/// No captured event, of any test of this binary so far, leaks a forbidden needle or one of `extra`.
#[track_caller]
fn assert_capture_clean(extra: &[String]) {
    let leaking: Vec<String> = capture()
        .texts()
        .into_iter()
        .filter(|line| !leaks(line, extra).is_empty())
        .collect();
    assert!(
        leaking.is_empty(),
        "tracing events leak a secret:\n{}",
        leaking.join("\n")
    );
}

/// The `Display` and `Debug` of `err` and of every cause under it, as a facade printing the whole chain shows them.
fn chain_text(err: &(dyn std::error::Error + 'static)) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let mut next = Some(err);
    while let Some(err) = next {
        write!(text, "{err} | {err:?} | {err:#?} || ").unwrap();
        next = err.source();
    }
    text
}

fn manual_clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::new(SystemTime::UNIX_EPOCH))
}

/// A store environment that holds secrets the store does not use (explicit credentials win, and no proxy is named):
/// none of its values may show anywhere.
fn secret_environment() -> Environment {
    Environment::empty()
        .with_var("PERSIA_UNREAD_VARIABLE", "FAKE-ENV-UNREAD-1")
        .with_var("AWS_SESSION_TOKEN", "FAKE-ENV-SESSION-4")
        .with_var("AZURE_CLIENT_SECRET", "FAKE-ENV-AZ-CS-5")
        .with_var("NO_PROXY", "FAKE-ENV-NO-PROXY.example")
}

/// Options for a scripted server: plain HTTP, one attempt, a manual clock, a seeded jitter.
fn scripted_options(clock: &Arc<ManualClock>) -> CloudOptions {
    CloudOptions::new()
        .environment(secret_environment())
        .allow_http(true)
        .conditional_put(true)
        .compare_and_swap(true)
        .retry(RetryPolicy::NONE)
        .clock(Arc::clone(clock) as Arc<dyn persia_storage::retry::Clock>)
        .jitter_seed(11)
        .region("eu-west-1")
}

fn aws_keys() -> Credentials {
    Credentials::aws_keys(AKID, AWS_SECRET).aws_session_token(SESSION)
}

/// A GCS service-account key whose private key is fake; `disable_oauth` so the library neither parses it nor asks
/// Google for a token.
fn gcs_key(kind: &str, disable_oauth: bool) -> String {
    format!(
        r#"{{"type": "{kind}", "project_id": "p", "private_key_id": "FAKE-KEY-ID-2",
            "private_key": "-----BEGIN PRIVATE KEY-----\n{GCS_PRIVATE_KEY}\n-----END PRIVATE KEY-----\n",
            "client_email": "svc@p.iam.gserviceaccount.com", "client_id": "FAKE-GCS-CLIENT-ID",
            "disable_oauth": {disable_oauth}}}"#
    )
}

fn authorized_user_file() -> String {
    r#"{"type": "authorized_user", "client_id": "FAKE-GCS-CLIENT-ID", "client_secret": "FAKE-GCS-CLIENT-SECRET",
        "refresh_token": "FAKE-GCS-REFRESH-TOKEN"}"#
        .to_owned()
}

fn url(text: &str) -> CloudUrl {
    CloudUrl::parse(text).unwrap()
}

fn key(test: &str) -> Key {
    Key::new(format!("hygiene/{test}/00000000000000000001.mf")).unwrap()
}

/// A case of `every_environment_refusal_names_the_variable_and_never_a_value`: the URL, the variables, the name the
/// refusal must give.
type EnvCase<'a> = (&'a str, Vec<(&'a str, String)>, &'a str);

/// A scripted answer to a request on a server at an endpoint (`None`: no answer).
type Answer = fn(&Head, &str) -> Option<String>;

// ---------------------------------------------------------------------------------------------------------------------
// A scripted HTTP/1.1 server on raw sockets: each connection runs the script, which may echo what it read, stall,
// reset, or answer garbage. Every request is recorded, so a test knows the exact `Authorization` it must not find.

/// A request's head as the server read it.
#[derive(Debug, Clone)]
struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The whole head as one line, for echoing.
    fn dump(&self) -> String {
        use std::fmt::Write as _;
        let mut text = format!("{} {}", self.method, self.target);
        for (name, value) in &self.headers {
            write!(text, "; {name}: {value}").unwrap();
        }
        text
    }
}

/// Holds stalled connections until the server is dropped.
#[derive(Default)]
struct Release(Mutex<bool>, Condvar);

impl Release {
    fn wait(&self) {
        let mut released = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while !*released {
            released = self
                .1
                .wait(released)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn release(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.1.notify_all();
    }
}

/// One accepted connection, as a script sees it.
struct Conn {
    reader: BufReader<TcpStream>,
    seen: Arc<Mutex<Vec<Head>>>,
    release: Arc<Release>,
    endpoint: String,
}

impl Conn {
    /// Reads one request (head and `Content-Length` body) and records its head; `None` if the client went away.
    fn request(&mut self) -> Option<Head> {
        let mut line = String::new();
        if self.reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next()?.to_owned();
        let target = parts.next()?.to_owned();
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            if self.reader.read_line(&mut header).ok()? == 0 {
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
        let head = Head {
            method,
            target,
            headers,
        };
        let length: usize = head
            .header("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        self.reader.read_exact(&mut body).ok()?;
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(head.clone());
        Some(head)
    }

    /// Writes `bytes`; a client that went away is not the script's failure.
    fn write(&mut self, bytes: impl AsRef<[u8]>) {
        let stream = self.reader.get_mut();
        if stream.write_all(bytes.as_ref()).is_ok() {
            drop(stream.flush());
        }
    }

    /// Keeps the connection open, unanswered, until the server is dropped.
    fn hold(&self) {
        self.release.wait();
    }

    /// Closes the connection with the request unread, once it has arrived: the kernel answers with a reset.
    /// The head is recorded from a `peek`, so its bytes stay unread.
    fn reset(self) {
        let mut buf = vec![0u8; 64 * 1024];
        let n = self.reader.get_ref().peek(&mut buf).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
        let mut lines = text.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split_whitespace();
        let head = Head {
            method: first.next().unwrap_or_default().to_owned(),
            target: first.next().unwrap_or_default().to_owned(),
            headers: lines
                .take_while(|line| !line.is_empty())
                .filter_map(|line| line.split_once(':'))
                .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
                .collect(),
        };
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(head);
        drop(self.reader);
    }
}

struct Raw {
    endpoint: String,
    seen: Arc<Mutex<Vec<Head>>>,
    release: Arc<Release>,
}

impl Raw {
    fn start(script: impl Fn(Conn) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let release = Arc::new(Release::default());
        let script = Arc::new(script);
        let (seen2, release2, endpoint2) =
            (Arc::clone(&seen), Arc::clone(&release), endpoint.clone());
        thread::Builder::new()
            .name("raw-accept".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { return };
                    let conn = Conn {
                        reader: BufReader::new(stream),
                        seen: Arc::clone(&seen2),
                        release: Arc::clone(&release2),
                        endpoint: endpoint2.clone(),
                    };
                    let script = Arc::clone(&script);
                    thread::Builder::new()
                        .name("raw-conn".to_owned())
                        .spawn(move || script(conn))
                        .unwrap();
                }
            })
            .unwrap();
        Self {
            endpoint,
            seen,
            release,
        }
    }

    fn seen(&self) -> Vec<Head> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `host:port`, for a proxy URL.
    fn authority(&self) -> &str {
        self.endpoint.strip_prefix("http://").unwrap()
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // Releases held connections. The accept thread stays blocked in `accept` until the process ends: harmless.
        self.release.release();
    }
}

/// What the wire carried that no text may show: every `Authorization`, `Proxy-Authorization`, session and metadata
/// token value, the signature of a signed request, and a query that holds a signature.
fn wire_secrets(heads: &[Head]) -> Vec<String> {
    let mut secrets = Vec::new();
    for head in heads {
        for name in [
            "authorization",
            "proxy-authorization",
            "x-amz-security-token",
            "x-aws-ec2-metadata-token",
        ] {
            if let Some(value) = head.header(name) {
                secrets.push(value.to_owned());
                if let Some((_, signature)) = value.split_once("Signature=") {
                    secrets.push(signature.to_owned());
                }
                if let Some((_, rest)) = value.split_once(' ') {
                    secrets.push(rest.to_owned());
                }
            }
        }
        if let Some((_, query)) = head.target.split_once('?')
            && query.contains("sig")
        {
            secrets.push(query.to_owned());
        }
    }
    secrets.retain(|secret| secret.len() >= 8);
    secrets
}

const LAST_MODIFIED: &str = "Last-Modified: Wed, 23 Dec 2026 10:00:00 GMT\r\n";

/// A response that echoes everything the request carried, and the fixed secrets, in its body, its reason phrase and
/// its headers; `extra` is more header lines (each ending in `\r\n`).
fn echo(status: u16, head: &Head, extra: &str) -> String {
    let authorization = head.header("authorization").unwrap_or("none");
    let proxy_authorization = head.header("proxy-authorization").unwrap_or("none");
    // A 404's code says what is missing (ROADMAP 12.1.6).
    let code = if status == 404 {
        "NoSuchKey"
    } else {
        "AccessDenied"
    };
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code><Message>FAKE-ECHO-BODY \
         {AKID} {AWS_SECRET} {SESSION} {SAS} {AZURE_KEY} {PROXY_PASSWORD} {GCS_PRIVATE_KEY}</Message>\
         <Request>{}</Request></Error>",
        head.dump()
    );
    format!(
        "HTTP/1.1 {status} FAKE-ECHO-REASON {AWS_SECRET}\r\nContent-Length: {}\r\nContent-Type: application/xml\r\n\
         ETag: \"FAKE-ECHO-ETAG\"\r\n{LAST_MODIFIED}x-amz-request-id: FAKE-ECHO-HEADER {SESSION}\r\n\
         x-echo-authorization: {authorization}\r\nx-echo-proxy-authorization: {proxy_authorization}\r\n\
         x-echo-target: {}\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len(),
        head.target,
    )
}

fn plain(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nETag: \"e1\"\r\n{LAST_MODIFIED}Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Every call of the `Storage` trait on `key` (and a listing of its directory), each error kept with its call.
fn every_call<S: Storage>(store: &S, key: &Key) -> Vec<(&'static str, persia_storage::Error)> {
    let prefix = KeyPrefix::new(key.as_str().rsplit_once('/').unwrap().0.to_owned() + "/").unwrap();
    let mut errors = Vec::new();
    if let Err(err) = store.get(key) {
        errors.push(("get", err));
    }
    if let Err(err) = store.get_range(key, 0..4) {
        errors.push(("get_range", err));
    }
    if let Err(err) = store.put(key, Bytes::from_static(b"data")) {
        errors.push(("put", err));
    }
    if let Err(err) = store.put_if_absent(key, Bytes::from_static(b"data")) {
        errors.push(("put_if_absent", err));
    }
    if let Err(err) = store.list(&prefix) {
        errors.push(("list", err));
    }
    if let Err(err) = store.delete(key) {
        errors.push(("delete", err));
    }
    errors
}

/// Runs every call against a store on `server` (through `TracedStorage`), and checks that no error, no `Debug` of
/// the store and no tracing event shows a secret; returns the errors' kinds by call, for the caller's assertions.
fn check_every_call(
    what: &str,
    server: &Raw,
    store: CloudStorage,
    case: &str,
) -> Vec<(&'static str, ErrorKind)> {
    capture();
    let clock = manual_clock();
    let traced = TracedStorage::with_clock(store, clock);
    let key = key(case);
    let errors = bounded(what, Duration::from_secs(60), {
        let key = key.clone();
        move || {
            let errors = every_call(&traced, &key);
            let shown = format!("{:?} {:#?}", traced.inner(), traced.inner());
            (errors, shown)
        }
    });
    let (errors, shown) = errors;
    let wire = wire_secrets(&server.seen());
    assert!(
        !server.seen().is_empty(),
        "{what}: no request reached the server"
    );
    assert_clean(&format!("{what}: the store's Debug"), &shown, &wire);
    for (call, err) in &errors {
        let text = chain_text(err);
        assert_clean(&format!("{what}: {call}"), &text, &wire);
        // The error is the call's: it names the key (or the listed prefix), or is `Unsupported`.
        assert!(
            text.contains(&format!("hygiene/{case}")) || err.kind() == ErrorKind::Unsupported,
            "{what}: {call}: {text}"
        );
    }
    assert_capture_clean(&wire);
    // The wrapper's events for this test's key were captured: the capture is not vacuous.
    let traced_events = capture()
        .texts()
        .into_iter()
        .filter(|line| {
            line.contains("storage request") && line.contains(&format!("hygiene/{case}"))
        })
        .count();
    assert!(
        traced_events >= 6,
        "{what}: {traced_events} TracedStorage events"
    );
    errors
        .iter()
        .map(|(call, err)| (*call, err.kind()))
        .collect()
}

fn kind_of(kinds: &[(&'static str, ErrorKind)], call: &str) -> Option<ErrorKind> {
    kinds.iter().find(|(c, _)| *c == call).map(|(_, k)| *k)
}

// ---------------------------------------------------------------------------------------------------------------------
// 1. Debug.

#[test]
fn debug_of_options_credentials_environment_and_proxy_shows_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("FAKE-PATH-DIR").join("adc.json");
    let every_credentials = [
        Credentials::aws_keys(AKID, AWS_SECRET),
        aws_keys(),
        Credentials::gcs_service_account_key(gcs_key("service_account", true)),
        Credentials::gcs_credentials_file(&file),
        Credentials::azure_access_key(AZURE_KEY),
        Credentials::azure_sas(SAS),
        Credentials::azure_sas(format!("?{SAS}")),
        Credentials::azure_client_secret("FAKE-TENANT-ID", "FAKE-CLIENT-ID", AZURE_CLIENT_SECRET),
        Credentials::azure_managed_identity(Some("FAKE-MI-CLIENT-ID".to_owned())),
        Credentials::azure_managed_identity(None),
        // A session token on another kind: refused at open, still never shown.
        Credentials::azure_access_key(AZURE_KEY).aws_session_token(SESSION),
    ];
    let proxies = [
        Proxy::url(format!("http://user:{PROXY_PASSWORD}@proxy.test:3128")),
        Proxy::url(format!(
            "https://FAKE-PROXY-USER:{PROXY_PASSWORD}@proxy.test"
        )),
        Proxy::url("http://FAKE-PROXY-TOKEN-AS-USER@proxy.test:3128"),
        Proxy::url(format!("user:{PROXY_PASSWORD}@proxy.test:3128")),
        Proxy::url("http://user:FAKE%2DPROXY%40PW@proxy.test:3128"),
        // An unencoded `@` in the password: the user information ends at the last `@`.
        Proxy::url(format!("http://user:{PROXY_PASSWORD}@x@proxy.test:3128")),
        Proxy::url(format!(
            "http://user:{PROXY_PASSWORD}@proxy.test:3128/?FAKE-Q#FAKE-F"
        )),
        Proxy::url(format!("socks5h://user:{PROXY_PASSWORD}@proxy.test:1080")),
        Proxy::url("http://proxy.test:3128?FAKE-QUERY-ONLY"),
        Proxy::none(),
    ];
    let environment = secret_environment()
        .with_var("AWS_ACCESS_KEY_ID", "FAKE-ENV-AKID-2")
        .with_var("AWS_SECRET_ACCESS_KEY", "FAKE-ENV-SECRET-3")
        .with_var("AZURE_STORAGE_KEY", "FAKEENVAZUREKEY00000000000000000")
        .with_var("AZURE_STORAGE_SAS_TOKEN", "sv=1&sig=FAKE-ENV-SAS")
        .with_var(
            "HTTPS_PROXY",
            format!("http://user:{ENV_PROXY_PASSWORD}@proxy.test:3128"),
        )
        .with_var("GOOGLE_APPLICATION_CREDENTIALS", &file);
    let shown = format!("{environment:?} {environment:#?}");
    assert_clean("Environment", &shown, &[]);
    assert!(
        shown.contains("AWS_SECRET_ACCESS_KEY") && shown.contains("HTTPS_PROXY"),
        "{shown}"
    );
    for proxy in &proxies {
        assert_clean("Proxy", &format!("{proxy:?} {proxy:#?}"), &[]);
    }
    for credentials in &every_credentials {
        let shown = format!("{credentials:?} {credentials:#?}");
        assert_clean("Credentials", &shown, &[]);
        assert!(shown.starts_with("Credentials("), "{shown}");
        for proxy in &proxies {
            for endpoint in [
                None,
                Some("https://s3.test:9000/base".to_owned()),
                Some("https://FAKE-EP-USER:FAKE-EP-PW@s3.test/base?X-Amz-Signature=FAKE-SIG#FAKE-FRAG".to_owned()),
                // A path that holds a value of the environment is scrubbed (the options' Debug knows them all).
                Some("https://s3.test/FAKE-ENV-UNREAD-1".to_owned()),
            ] {
                let mut options = CloudOptions::new()
                    .credentials(credentials.clone())
                    .proxy(proxy.clone())
                    .environment(environment.clone());
                if let Some(endpoint) = endpoint {
                    options = options.endpoint(endpoint);
                }
                assert_clean("CloudOptions", &format!("{options:?} {options:#?}"), &[]);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn an_environment_value_that_is_not_utf8_is_never_shown() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let mut bytes = b"FAKE-NOT-UTF8-SECRET".to_vec();
    bytes.push(0xff);
    let environment = Environment::empty()
        .with_var("AWS_ACCESS_KEY_ID", "FAKE-NOT-UTF8-ID")
        .with_var("AWS_SECRET_ACCESS_KEY", OsString::from_vec(bytes));
    assert_clean(
        "Environment",
        &format!("{environment:?} {environment:#?}"),
        &[],
    );
    let options = CloudOptions::new().environment(environment);
    assert_clean("CloudOptions", &format!("{options:?}"), &[]);
    // The open refuses it by name (SPEC §10.3), never quoting it.
    let err = CloudStorage::open(&url("s3://bucket"), options).unwrap_err();
    let text = chain_text(&err);
    assert_clean("OpenError", &text, &[]);
    assert!(
        text.contains("AWS_SECRET_ACCESS_KEY is not UTF-8"),
        "{text}"
    );
}

#[test]
fn debug_of_a_store_of_each_provider_shows_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let secret_dir = dir.path().join("FAKE-PATH-DIR");
    std::fs::create_dir_all(&secret_dir).unwrap();
    let adc = secret_dir.join("adc.json");
    std::fs::write(&adc, authorized_user_file()).unwrap();
    let sa = secret_dir.join("sa.json");
    std::fs::write(&sa, gcs_key("service_account", true)).unwrap();
    let token_file = secret_dir.join("token");
    std::fs::write(&token_file, "FAKE-TOKEN-FILE-CONTENT").unwrap();
    let env_proxy = |environment: Environment| {
        environment
            .with_var(
                "HTTPS_PROXY",
                format!("http://user:{ENV_PROXY_PASSWORD}@proxy.test:3128"),
            )
            .with_var(
                "http_proxy",
                format!("http://FAKE-ENV-PROXY-USER:{ENV_PROXY_PASSWORD}@proxy.test:8080/"),
            )
    };
    let explicit_proxy = Proxy::url(format!("http://user:{PROXY_PASSWORD}@proxy.test:3128"));
    let cases: Vec<(&str, CloudOptions)> = vec![
        (
            "s3://bucket/apps",
            CloudOptions::new().credentials(aws_keys()),
        ),
        (
            "gs://bucket/apps",
            CloudOptions::new().credentials(Credentials::gcs_service_account_key(gcs_key(
                "service_account",
                true,
            ))),
        ),
        (
            "gs://bucket/apps",
            CloudOptions::new().credentials(Credentials::gcs_credentials_file(&adc)),
        ),
        (
            "gs://bucket/apps",
            CloudOptions::new().credentials(Credentials::gcs_credentials_file(&sa)),
        ),
        (
            "az://acct/cont/apps",
            CloudOptions::new().credentials(Credentials::azure_access_key(AZURE_KEY)),
        ),
        (
            "az://acct/cont/apps",
            CloudOptions::new().credentials(Credentials::azure_sas(SAS)),
        ),
        (
            "az://acct/cont/apps",
            CloudOptions::new().credentials(Credentials::azure_client_secret(
                "FAKE-TENANT-ID",
                "FAKE-CLIENT-ID",
                AZURE_CLIENT_SECRET,
            )),
        ),
        (
            "az://acct/cont/apps",
            CloudOptions::new().credentials(Credentials::azure_managed_identity(Some(
                "FAKE-MI-ID".to_owned(),
            ))),
        ),
    ];
    let environments: Vec<(&str, Environment)> = vec![
        (
            "s3://bucket/apps",
            Environment::empty()
                .with_var("AWS_ACCESS_KEY_ID", "FAKE-ENV-AKID-2")
                .with_var("AWS_SECRET_ACCESS_KEY", "FAKE-ENV-SECRET-3")
                .with_var("AWS_SESSION_TOKEN", "FAKE-ENV-SESSION-4")
                .with_var("AWS_REGION", "FAKE-ENV-REGION"),
        ),
        (
            "s3://bucket/apps",
            Environment::empty()
                .with_var("AWS_WEB_IDENTITY_TOKEN_FILE", &token_file)
                .with_var("AWS_ROLE_ARN", "arn:aws:iam::0:role/FAKE-ROLE")
                .with_var("AWS_ROLE_SESSION_NAME", "FAKE-SESSION-NAME"),
        ),
        (
            "s3://bucket/apps",
            Environment::empty()
                .with_var(
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                    "http://127.0.0.1:9/FAKE-CONTAINER-PATH",
                )
                .with_var("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", &token_file)
                .with_var(
                    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
                    "FAKE-CONTAINER-TOKEN-BY-VALUE",
                ),
        ),
        (
            "s3://bucket/apps",
            Environment::empty().with_var(
                "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
                "/v2/FAKE-RELATIVE-URI",
            ),
        ),
        (
            "s3://bucket/apps",
            Environment::empty().with_var(
                "AWS_EC2_METADATA_SERVICE_ENDPOINT",
                "http://127.0.0.1:9/FAKE-IMDS-PATH",
            ),
        ),
        (
            "gs://bucket/apps",
            Environment::empty().with_var("GOOGLE_APPLICATION_CREDENTIALS", &adc),
        ),
        (
            "gs://bucket/apps",
            Environment::empty().with_var("GOOGLE_APPLICATION_CREDENTIALS", &sa),
        ),
        (
            "az://acct/cont/apps",
            Environment::empty().with_var("AZURE_STORAGE_KEY", "FAKEENVAZUREKEY00000000000000000"),
        ),
        (
            "az://acct/cont/apps",
            Environment::empty()
                .with_var("AZURE_CLIENT_ID", "FAKE-ENV-AZ-CLIENT")
                .with_var("AZURE_TENANT_ID", "FAKE-ENV-AZ-TENANT")
                .with_var("AZURE_CLIENT_SECRET", "FAKE-ENV-AZ-CS-5")
                .with_var(
                    "AZURE_AUTHORITY_HOST",
                    "https://login.test/FAKE-AUTHORITY-PATH",
                ),
        ),
        (
            "az://acct/cont/apps",
            Environment::empty()
                .with_var("AZURE_CLIENT_ID", "FAKE-ENV-AZ-CLIENT")
                .with_var("AZURE_TENANT_ID", "FAKE-ENV-AZ-TENANT")
                .with_var("AZURE_FEDERATED_TOKEN_FILE", &token_file),
        ),
        (
            "az://acct/cont/apps",
            Environment::empty().with_var("AZURE_STORAGE_SAS_TOKEN", "sv=1&sig=FAKE-ENV-SAS"),
        ),
        (
            "az://acct/cont/apps",
            Environment::empty()
                .with_var("IDENTITY_ENDPOINT", "http://127.0.0.1:9/FAKE-IDENTITY-PATH")
                .with_var("IDENTITY_HEADER", "FAKE-IDENTITY-HEADER"),
        ),
    ];
    let mut opened = 0;
    let all = cases
        .into_iter()
        .map(|(u, options)| (u, options.environment(env_proxy(secret_environment()))))
        .chain(environments.into_iter().map(|(u, environment)| {
            (
                u,
                CloudOptions::new().environment(env_proxy(
                    environment.with_var("NO_PROXY", "FAKE-ENV-NO-PROXY"),
                )),
            )
        }))
        .flat_map(|(u, options)| {
            [
                (u, options.clone()),
                (u, options.clone().proxy(explicit_proxy.clone())),
                (
                    u,
                    options
                        .proxy(Proxy::none())
                        .endpoint("http://127.0.0.1:9/base")
                        .allow_http(true),
                ),
            ]
        });
    for (u, options) in all {
        let shown_options = format!("{options:?} {options:#?}");
        assert_clean(&format!("{u}: CloudOptions"), &shown_options, &[]);
        match CloudStorage::open(&url(u), options) {
            Ok(store) => {
                opened += 1;
                let shown = format!("{store:?} {store:#?}");
                assert_clean(&format!("{u}: CloudStorage"), &shown, &[]);
            }
            Err(err) => assert_clean(&format!("{u}: OpenError"), &chain_text(&err), &[]),
        }
    }
    // The stores do open: the Debug checked is a store's, not only an error's.
    assert!(opened >= 50, "{opened} stores opened");
}

#[test]
fn a_store_debug_scrubs_a_configured_secret_from_its_endpoint_as_the_options_debug_does() {
    // SPEC §10.1.2 Secrets: `CloudStorage`'s Debug, like `CloudOptions`', never shows a credential or a value of the
    // store's environment. The options' Debug scrubs one an endpoint's path holds (options.rs, `debug_shows_no_secret`);
    // the store's must too. Every case is checked before the test fails, so its message lists them all.
    let mut leaking = Vec::new();
    for (endpoint, options) in [
        (
            format!("http://127.0.0.1:9/{AWS_SECRET}"),
            CloudOptions::new().credentials(Credentials::aws_keys(AKID, AWS_SECRET)),
        ),
        (
            "http://127.0.0.1:9/FAKE-ENV-UNREAD-1".to_owned(),
            CloudOptions::new().credentials(aws_keys()),
        ),
        (
            format!("http://127.0.0.1:9/{PROXY_PASSWORD}"),
            CloudOptions::new()
                .credentials(aws_keys())
                .proxy(Proxy::url(format!(
                    "http://user:{PROXY_PASSWORD}@proxy.test:3128"
                ))),
        ),
    ] {
        let options = options
            .environment(secret_environment())
            .allow_http(true)
            .endpoint(endpoint.clone());
        assert_clean("CloudOptions", &format!("{options:?}"), &[]);
        let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
        let shown = format!("{store:?}");
        if !leaks(&shown, &[]).is_empty() {
            leaking.push(shown);
        }
    }
    assert!(
        leaking.is_empty(),
        "CloudStorage's Debug leaks:\n{}",
        leaking.join("\n")
    );
}

#[test]
fn user_information_with_a_slash_never_shows_in_a_proxy_or_options_debug() {
    // A password with an unencoded `/` (AWS secret keys have them) still is user information: SPEC §10.1.2 says the
    // Debug shows a proxy and an endpoint "without its user information". Every text is checked before the test fails.
    let proxy = Proxy::url("http://user:FAKE/PROXY/PW@proxy.test:3128");
    let options = CloudOptions::new()
        .environment(Environment::empty())
        .endpoint("https://AKIDEXAMPLE:FAKE/SECRET+KEY@s3.test")
        .proxy(proxy.clone());
    // The open refuses both by rule, never quoting them.
    let err = CloudStorage::open(&url("s3://bucket"), options.clone()).unwrap_err();
    let leaking: Vec<String> = [
        format!("Proxy: {proxy:?}"),
        format!("CloudOptions: {options:?}"),
        format!("OpenError: {}", chain_text(&err)),
    ]
    .into_iter()
    .filter(|text| !leaks(text, &[]).is_empty())
    .collect();
    assert!(leaking.is_empty(), "leaks:\n{}", leaking.join("\n"));
}

// ---------------------------------------------------------------------------------------------------------------------
// 2a. Open errors.

#[test]
fn every_environment_refusal_names_the_variable_and_never_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let bad_json = dir.path().join("FAKE-PATH-not-json.json");
    std::fs::write(&bad_json, format!("FAKE-KEY-not-json {GCS_PRIVATE_KEY}")).unwrap();
    let no_type = dir.path().join("no-type.json");
    std::fs::write(
        &no_type,
        format!(r#"{{"private_key": "{GCS_PRIVATE_KEY}"}}"#),
    )
    .unwrap();
    let external = dir.path().join("external.json");
    std::fs::write(&external, gcs_key("external_account", false)).unwrap();
    let escaped = dir.path().join("escaped.json");
    std::fs::write(
        &escaped,
        format!(r#"{{"type": "FAKE\u002dESCAPED", "private_key": "{GCS_PRIVATE_KEY}"}}"#),
    )
    .unwrap();
    let not_a_name = dir.path().join("not-a-name.json");
    std::fs::write(
        &not_a_name,
        format!(
            r#"{{"type": "-----BEGIN PRIVATE KEY----- {GCS_PRIVATE_KEY}", "private_key": "x"}}"#
        ),
    )
    .unwrap();
    let env_valued = dir.path().join("env-valued.json");
    std::fs::write(&env_valued, r#"{"type": "FAKE-ENV-UNREAD-1"}"#).unwrap();
    let bad_key = dir.path().join("bad-key.json");
    std::fs::write(&bad_key, gcs_key("service_account", false)).unwrap();
    let home = dir.path().join("FAKE-HOME");
    std::fs::create_dir_all(home.join(".config/gcloud")).unwrap();
    std::fs::write(
        home.join(".config/gcloud/application_default_credentials.json"),
        gcs_key("impersonated_service_account", false),
    )
    .unwrap();
    let token_file = dir.path().join("FAKE-TOKEN-FILE");
    std::fs::write(&token_file, "FAKE-TOKEN-FILE-CONTENT").unwrap();

    let s3 = "s3://bucket/apps";
    let gs = "gs://bucket/apps";
    let az = "az://acct/cont/apps";
    let cases: Vec<EnvCase<'_>> = vec![
        (
            s3,
            vec![("AWS_ACCESS_KEY_ID", "FAKE-ENV-AKID-2".into())],
            "AWS_ACCESS_KEY_ID",
        ),
        (
            s3,
            vec![("AWS_SECRET_ACCESS_KEY", "FAKE-ENV-SECRET-3".into())],
            "AWS_SECRET_ACCESS_KEY",
        ),
        (
            s3,
            vec![
                (
                    "AWS_WEB_IDENTITY_TOKEN_FILE",
                    token_file.display().to_string(),
                ),
                ("AWS_ROLE_ARN", "arn:aws:iam::0:role/FAKE-ROLE".into()),
                (
                    "AWS_ENDPOINT_URL_STS",
                    "http://sts.test/FAKE-STS-PATH".into(),
                ),
            ],
            "AWS_ENDPOINT_URL_STS",
        ),
        (
            s3,
            vec![
                (
                    "AWS_WEB_IDENTITY_TOKEN_FILE",
                    token_file.display().to_string(),
                ),
                ("AWS_ROLE_ARN", "arn:aws:iam::0:role/FAKE-ROLE".into()),
                (
                    "AWS_ENDPOINT_URL_STS",
                    "https://u:FAKE-STS-PW@sts.test".into(),
                ),
            ],
            "AWS_ENDPOINT_URL_STS",
        ),
        (
            s3,
            vec![
                (
                    "AWS_WEB_IDENTITY_TOKEN_FILE",
                    token_file.display().to_string(),
                ),
                ("AWS_ROLE_ARN", "arn:aws:iam::0:role/FAKE-ROLE".into()),
                (
                    "AWS_ENDPOINT_URL_STS",
                    "https://sts.test/?X-Amz-Signature=FAKE-STS-SIG".into(),
                ),
            ],
            "AWS_ENDPOINT_URL_STS",
        ),
        (
            s3,
            vec![
                (
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                    "http://127.0.0.1:9/FAKE".into(),
                ),
                (
                    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
                    "FAKE-CONTAINER-TOKEN-BY-VALUE".into(),
                ),
            ],
            "AWS_CONTAINER_AUTHORIZATION_TOKEN",
        ),
        (
            s3,
            vec![(
                "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                "http://127.0.0.1:9/FAKE".into(),
            )],
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        ),
        (
            s3,
            vec![
                (
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                    "http://creds.test/FAKE-CONTAINER-PATH".into(),
                ),
                (
                    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
                    token_file.display().to_string(),
                ),
            ],
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        ),
        (
            s3,
            vec![
                (
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                    "https://u:FAKE-CONTAINER-PW@creds.test".into(),
                ),
                (
                    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
                    token_file.display().to_string(),
                ),
            ],
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        ),
        (
            s3,
            vec![
                ("AWS_EC2_METADATA_DISABLED", "true".into()),
                ("AWS_SESSION_TOKEN", "FAKE-ENV-SESSION-4".into()),
            ],
            "AWS_EC2_METADATA_DISABLED",
        ),
        (
            s3,
            vec![("AWS_PROFILE", "FAKE-PROFILE".into())],
            "AWS_PROFILE",
        ),
        (
            s3,
            vec![("AWS_CONFIG_FILE", "/FAKE/config".into())],
            "AWS_CONFIG_FILE",
        ),
        (
            s3,
            vec![("AWS_SHARED_CREDENTIALS_FILE", "/FAKE/credentials".into())],
            "AWS_SHARED_CREDENTIALS_FILE",
        ),
        (
            s3,
            vec![(
                "AWS_EC2_METADATA_SERVICE_ENDPOINT",
                "http://169.254.169.254/?FAKE-IMDS-QUERY".into(),
            )],
            "AWS_EC2_METADATA_SERVICE_ENDPOINT",
        ),
        (
            s3,
            vec![(
                "AWS_EC2_METADATA_SERVICE_ENDPOINT",
                "http://u:FAKE-IMDS-PW@169.254.169.254".into(),
            )],
            "AWS_EC2_METADATA_SERVICE_ENDPOINT",
        ),
        (
            s3,
            vec![(
                "AWS_EC2_METADATA_SERVICE_ENDPOINT",
                "FAKE-IMDS-NO-SCHEME".into(),
            )],
            "AWS_EC2_METADATA_SERVICE_ENDPOINT",
        ),
        (
            s3,
            vec![(
                "HTTPS_PROXY",
                format!("socks5://user:{ENV_PROXY_PASSWORD}@proxy.test:1080"),
            )],
            "HTTPS_PROXY",
        ),
        (
            s3,
            vec![(
                "https_proxy",
                format!("http://user:{ENV_PROXY_PASSWORD}@proxy.test:3128/FAKE-PATH"),
            )],
            "https_proxy",
        ),
        (
            s3,
            vec![(
                "HTTP_PROXY",
                format!("http://user:{ENV_PROXY_PASSWORD}@proxy.test:3128?FAKE-Q"),
            )],
            "HTTP_PROXY",
        ),
        (
            s3,
            vec![(
                "http_proxy",
                format!("http://user:{ENV_PROXY_PASSWORD}%zz@proxy.test:3128"),
            )],
            "http_proxy",
        ),
        (
            s3,
            vec![(
                "ALL_PROXY",
                format!("http://user:{ENV_PROXY_PASSWORD}@x@proxy.test:3128"),
            )],
            "ALL_PROXY",
        ),
        (
            s3,
            vec![(
                "all_proxy",
                format!("http://user:{ENV_PROXY_PASSWORD}@proxy.test:99999"),
            )],
            "all_proxy",
        ),
        (
            s3,
            vec![("ALL_PROXY", format!("ftp://{ENV_PROXY_PASSWORD}"))],
            "ALL_PROXY",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                "/FAKE-PATH/missing.json".into(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                dir.path().display().to_string(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                bad_json.display().to_string(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                no_type.display().to_string(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                external.display().to_string(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                escaped.display().to_string(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                not_a_name.display().to_string(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![
                (
                    "GOOGLE_APPLICATION_CREDENTIALS",
                    env_valued.display().to_string(),
                ),
                ("PERSIA_UNREAD_VARIABLE", "FAKE-ENV-UNREAD-1".into()),
            ],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (
            gs,
            vec![(
                "GOOGLE_APPLICATION_CREDENTIALS",
                bad_key.display().to_string(),
            )],
            "GOOGLE_APPLICATION_CREDENTIALS",
        ),
        (gs, vec![("HOME", home.display().to_string())], "$HOME"),
        (
            az,
            vec![("AZURE_STORAGE_SAS_TOKEN", "FAKE-ENV-SAS-no-pairs".into())],
            "AZURE_STORAGE_SAS_TOKEN",
        ),
        (
            az,
            vec![("AZURE_STORAGE_KEY", "FAKE*ENV*AZURE*KEY*not*base64".into())],
            "AZURE_STORAGE_KEY",
        ),
        (
            az,
            vec![
                ("AZURE_CLIENT_ID", "FAKE-ENV-AZ-CLIENT".into()),
                ("AZURE_TENANT_ID", "FAKE-ENV-AZ-TENANT".into()),
                ("AZURE_CLIENT_SECRET", "FAKE-ENV-AZ-CS-5".into()),
                (
                    "AZURE_AUTHORITY_HOST",
                    "https://u:FAKE-AUTHORITY-PW@login.test".into(),
                ),
            ],
            "AZURE_AUTHORITY_HOST",
        ),
        (
            az,
            vec![
                ("AZURE_CLIENT_ID", "FAKE-ENV-AZ-CLIENT".into()),
                ("AZURE_TENANT_ID", "FAKE-ENV-AZ-TENANT".into()),
                (
                    "AZURE_FEDERATED_TOKEN_FILE",
                    token_file.display().to_string(),
                ),
                (
                    "AZURE_AUTHORITY_HOST",
                    "https://login.test/?FAKE-AUTHORITY-Q".into(),
                ),
            ],
            "AZURE_AUTHORITY_HOST",
        ),
        (
            az,
            vec![
                (
                    "IDENTITY_ENDPOINT",
                    "http://localhost/msi?FAKE-IDENTITY-Q".into(),
                ),
                ("IDENTITY_HEADER", "FAKE-IDENTITY-HEADER".into()),
            ],
            "IDENTITY_ENDPOINT",
        ),
    ];
    for (u, vars, name) in cases {
        // The secret environment's values ride along: none may show either.
        let environment = vars
            .iter()
            .fold(secret_environment(), |environment, (n, v)| {
                environment.with_var(n, v)
            });
        let options = CloudOptions::new().environment(environment);
        let err = match CloudStorage::open(&url(u), options) {
            Err(err) => err,
            Ok(store) => panic!("{u} {name}: opened {store:?}"),
        };
        let text = chain_text(&err);
        assert!(matches!(err, OpenError::Config { .. }), "{name}: {text}");
        assert_clean(&format!("{u} {name}"), &text, &[]);
        assert!(text.contains(name), "{name}: {text}");
    }
}

#[test]
fn every_option_refusal_names_the_option_and_never_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("FAKE-PATH-DIR").join("missing.json");
    let s3 = "s3://bucket/apps";
    let gs = "gs://bucket/apps";
    let az = "az://acct/cont/apps";
    let proxy = |text: String| CloudOptions::new().proxy(Proxy::url(text));
    let cases: Vec<(&str, CloudOptions, &str)> = vec![
        (
            s3,
            CloudOptions::new().endpoint("http://AKID:FAKE-EP-PW@127.0.0.1:9000"),
            "endpoint",
        ),
        (
            s3,
            CloudOptions::new().endpoint("https://FAKE-EP-USER@s3.test"),
            "endpoint",
        ),
        (
            s3,
            CloudOptions::new()
                .endpoint(format!("https://s3.test/?X-Amz-Signature=FAKE-SIG&{SAS}")),
            "endpoint",
        ),
        (
            s3,
            CloudOptions::new().endpoint("https://s3.test/#FAKE-FRAG"),
            "endpoint",
        ),
        (
            s3,
            CloudOptions::new().endpoint("FAKE-EP-NO-SCHEME.test"),
            "endpoint",
        ),
        (
            s3,
            CloudOptions::new().endpoint("https://s3.test:FAKE-PORT"),
            "endpoint",
        ),
        (
            s3,
            proxy(format!("socks5://user:{PROXY_PASSWORD}@proxy.test:1080")),
            "proxy",
        ),
        (
            s3,
            proxy(format!(
                "http://user:{PROXY_PASSWORD}@proxy.test:3128/FAKE-PATH"
            )),
            "proxy",
        ),
        (
            s3,
            proxy(format!(
                "http://user:{PROXY_PASSWORD}@proxy.test:3128?FAKE-Q"
            )),
            "proxy",
        ),
        (
            s3,
            proxy(format!("http://user:{PROXY_PASSWORD}@proxy.test#FAKE-F")),
            "proxy",
        ),
        (
            s3,
            proxy(format!("http://user:{PROXY_PASSWORD}%zz@proxy.test")),
            "proxy",
        ),
        (
            s3,
            proxy(format!("http://user:{PROXY_PASSWORD}@x@proxy.test")),
            "proxy",
        ),
        (
            s3,
            proxy(format!("http://user:{PROXY_PASSWORD}@proxy.test:99999")),
            "proxy",
        ),
        (
            s3,
            proxy(format!("ftp://user:{PROXY_PASSWORD}@proxy.test")),
            "proxy",
        ),
        (
            s3,
            proxy(format!("http://user:{PROXY_PASSWORD}@pro xy")),
            "proxy",
        ),
        (
            az,
            CloudOptions::new()
                .credentials(Credentials::azure_access_key(AZURE_KEY).aws_session_token(SESSION)),
            "credentials",
        ),
        (
            az,
            CloudOptions::new().credentials(Credentials::azure_sas(SAS).aws_session_token(SESSION)),
            "credentials",
        ),
        (
            gs,
            CloudOptions::new().credentials(
                Credentials::gcs_service_account_key(gcs_key("service_account", true))
                    .aws_session_token(SESSION),
            ),
            "credentials",
        ),
        (
            gs,
            CloudOptions::new().credentials(
                Credentials::gcs_credentials_file(&missing).aws_session_token(SESSION),
            ),
            "credentials",
        ),
        (
            s3,
            CloudOptions::new()
                .credentials(aws_keys())
                .idle_timeout(Duration::ZERO),
            "idle_timeout",
        ),
        (
            s3,
            CloudOptions::new()
                .credentials(aws_keys())
                .connect_timeout(Duration::from_secs(7200)),
            "connect_timeout",
        ),
    ];
    for (u, options, option) in cases {
        let options = options.environment(secret_environment());
        let err = match CloudStorage::open(&url(u), options) {
            Err(err) => err,
            Ok(store) => panic!("{option}: opened {store:?}"),
        };
        let text = chain_text(&err);
        assert!(
            matches!(err, OpenError::InvalidOption { option: named, .. } if named == option),
            "{option}: {text}"
        );
        assert_clean(option, &text, &[]);
    }
}

#[test]
fn credentials_refused_at_open_show_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let secret_dir = dir.path().join("FAKE-PATH-DIR");
    std::fs::create_dir_all(&secret_dir).unwrap();
    let missing = secret_dir.join("missing.json");
    let external = secret_dir.join("external.json");
    std::fs::write(&external, gcs_key("external_account", false)).unwrap();
    let bad_key = secret_dir.join("bad-key.json");
    std::fs::write(&bad_key, gcs_key("service_account", false)).unwrap();
    let gs = "gs://bucket/apps";
    let az = "az://acct/cont/apps";
    let config_cases: Vec<(&str, Credentials)> = vec![
        // The library refuses the fake private key: its error, which could quote the key, is dropped.
        (
            gs,
            Credentials::gcs_service_account_key(gcs_key("service_account", false)),
        ),
        (
            gs,
            Credentials::gcs_service_account_key(gcs_key("external_account", false)),
        ),
        (
            gs,
            Credentials::gcs_service_account_key(gcs_key("authorized_user", false)),
        ),
        (
            gs,
            Credentials::gcs_service_account_key(format!("FAKE-KEY-not-json {GCS_PRIVATE_KEY}")),
        ),
        (
            gs,
            Credentials::gcs_service_account_key(format!(r#"{{"type": "a b {GCS_PRIVATE_KEY}"}}"#)),
        ),
        (
            gs,
            Credentials::gcs_service_account_key(format!(r#"{{"type": "{GCS_PRIVATE_KEY}x\n"}}"#)),
        ),
        (gs, Credentials::gcs_credentials_file(&missing)),
        (gs, Credentials::gcs_credentials_file(&secret_dir)),
        (gs, Credentials::gcs_credentials_file(&external)),
        (gs, Credentials::gcs_credentials_file(&bad_key)),
        (
            az,
            Credentials::azure_access_key("FAKE*AZURE*KEY*not*base64"),
        ),
        (az, Credentials::azure_access_key("FAKEAZUREKEY0")),
        (az, Credentials::azure_sas("FAKE-SAS-no-pairs")),
        (az, Credentials::azure_sas("?FAKE-SAS&&==")),
    ];
    for (u, credentials) in config_cases {
        let kind = format!("{credentials:?}");
        let options = CloudOptions::new()
            .environment(secret_environment())
            .proxy(Proxy::url(format!(
                "http://user:{PROXY_PASSWORD}@proxy.test:3128"
            )))
            .credentials(credentials);
        let err = match CloudStorage::open(&url(u), options) {
            Err(err) => err,
            Ok(store) => panic!("{kind}: opened {store:?}"),
        };
        let text = chain_text(&err);
        assert!(matches!(err, OpenError::Config { .. }), "{kind}: {text}");
        assert_clean(&kind, &text, &[]);
    }
    // A type equal to a value of the environment is scrubbed from the message that names the type.
    let options = CloudOptions::new()
        .environment(secret_environment())
        .credentials(Credentials::gcs_service_account_key(
            r#"{"type": "FAKE-ENV-UNREAD-1"}"#,
        ));
    let text = chain_text(&CloudStorage::open(&url(gs), options).unwrap_err());
    assert_clean("a type equal to an environment value", &text, &[]);
    assert!(text.contains("<redacted>"), "{text}");

    // Every credential kind against every other provider: `OpenError::Credentials`, naming the provider only.
    let every = [
        aws_keys(),
        Credentials::gcs_service_account_key(gcs_key("service_account", true)),
        Credentials::gcs_credentials_file(&missing),
        Credentials::azure_access_key(AZURE_KEY),
        Credentials::azure_sas(SAS),
        Credentials::azure_client_secret("FAKE-TENANT-ID", "FAKE-CLIENT-ID", AZURE_CLIENT_SECRET),
        Credentials::azure_managed_identity(Some("FAKE-MI-ID".to_owned())),
    ];
    let mut mismatches = 0;
    for credentials in every {
        for u in ["s3://bucket/apps", gs, az] {
            let options = CloudOptions::new()
                .environment(secret_environment())
                .credentials(credentials.clone());
            match CloudStorage::open(&url(u), options) {
                Err(err @ OpenError::Credentials { .. }) => {
                    mismatches += 1;
                    assert_clean(&format!("{credentials:?} on {u}"), &chain_text(&err), &[]);
                }
                Err(err) => {
                    assert_clean(&format!("{credentials:?} on {u}"), &chain_text(&err), &[]);
                }
                Ok(store) => assert_clean(
                    &format!("{credentials:?} on {u}"),
                    &format!("{store:?}"),
                    &[],
                ),
            }
        }
    }
    assert_eq!(mismatches, 14);
}

#[test]
fn a_gcs_type_equal_to_the_proxy_password_is_scrubbed() {
    // SPEC §10.1.2 Secrets: a proxy's user information never reaches an error. The type a refusal names is scrubbed
    // of the configured secrets (chain.rs `unusable`); the proxy's password is one (CloudOptions::secrets lists it).
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("typed.json");
    std::fs::write(&file, format!(r#"{{"type": "{PROXY_PASSWORD}"}}"#)).unwrap();
    let mut leaking = Vec::new();
    for options in [
        CloudOptions::new()
            .environment(Environment::empty())
            .credentials(Credentials::gcs_service_account_key(format!(
                r#"{{"type": "{PROXY_PASSWORD}"}}"#
            ))),
        CloudOptions::new()
            .environment(Environment::empty())
            .credentials(Credentials::gcs_credentials_file(&file)),
        CloudOptions::new()
            .environment(Environment::empty().with_var("GOOGLE_APPLICATION_CREDENTIALS", &file)),
    ] {
        let options = options.proxy(Proxy::url(format!(
            "http://user:{PROXY_PASSWORD}@proxy.test:3128"
        )));
        let err = CloudStorage::open(&url("gs://bucket/apps"), options).unwrap_err();
        let text = chain_text(&err);
        if !leaks(&text, &[]).is_empty() {
            leaking.push(text);
        }
    }
    assert!(
        leaking.is_empty(),
        "a type equal to the proxy password leaks:\n{}",
        leaking.join("\n")
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// 2b. Storage errors from scripted servers, and 3. the tracing events of the same calls.

/// An S3 store with explicit, signed keys on `server`.
fn signed_s3(server: &Raw, clock: &Arc<ManualClock>, retry: RetryPolicy) -> CloudStorage {
    let options = scripted_options(clock)
        .endpoint(server.endpoint.clone())
        .credentials(aws_keys())
        .retry(retry);
    CloudStorage::open(&url("s3://bucket/apps"), options).unwrap()
}

fn few_retries() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(10),
        max_delay: Duration::from_millis(20),
    }
}

#[test]
fn signed_s3_errors_echoing_the_request_show_no_secret() {
    capture();
    // (name, the server's answer to a request, the kind a get must fail with).
    let scenarios: Vec<(&str, Answer, Option<ErrorKind>)> = vec![
        (
            "403",
            |head, _| Some(echo(403, head, "")),
            Some(ErrorKind::Denied),
        ),
        (
            "401",
            |head, _| Some(echo(401, head, "WWW-Authenticate: FAKE-ECHO-CHALLENGE\r\n")),
            Some(ErrorKind::Denied),
        ),
        (
            "500",
            |head, _| Some(echo(500, head, "")),
            Some(ErrorKind::Transient),
        ),
        (
            "503",
            |head, _| Some(echo(503, head, "Retry-After: 0\r\n")),
            Some(ErrorKind::Transient),
        ),
        (
            "400",
            |head, _| Some(echo(400, head, "")),
            Some(ErrorKind::Io),
        ),
        (
            "409",
            |head, _| Some(echo(409, head, "")),
            Some(ErrorKind::Transient),
        ),
        (
            "412",
            |head, _| Some(echo(412, head, "")),
            Some(ErrorKind::Io),
        ),
        (
            "416",
            |head, _| Some(echo(416, head, "")),
            Some(ErrorKind::Io),
        ),
        (
            "404",
            |head, _| Some(echo(404, head, "")),
            Some(ErrorKind::NotFound),
        ),
        (
            "501",
            |head, _| Some(echo(501, head, "")),
            Some(ErrorKind::Io),
        ),
        (
            "307",
            |head, endpoint| {
                Some(echo(
                    307,
                    head,
                    &format!(
                        "Location: {endpoint}/elsewhere?X-Amz-Signature=FAKE-ECHO-SIG&{SAS}&X-Amz-Security-Token={SESSION}\r\n"
                    ),
                ))
            },
            Some(ErrorKind::Io),
        ),
        (
            "301 without Location",
            |head, _| Some(echo(301, head, "x-amz-bucket-region: FAKE-ECHO-REGION\r\n")),
            Some(ErrorKind::Io),
        ),
        (
            "garbled",
            |head, _| {
                Some(format!(
                    "NOT HTTP FAKE-ECHO-GARBLED {AWS_SECRET} {}\r\n\r\n",
                    head.header("authorization").unwrap_or_default()
                ))
            },
            Some(ErrorKind::Transient),
        ),
        (
            "a 200 whose metadata does not parse",
            |head, _| {
                let body = format!("FAKE-ECHO-OK-BODY {AWS_SECRET}");
                Some(format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"e1\"\r\nLast-Modified: FAKE-ECHO-DATE {}\r\n\
                     Content-Range: bytes FAKE-ECHO-RANGE\r\nConnection: close\r\n\r\n{body}",
                    body.len(),
                    head.header("authorization").unwrap_or_default(),
                ))
            },
            None,
        ),
        (
            "a 200 listing that does not parse",
            |head, _| {
                let body = format!(
                    "<?xml version=\"1.0\"?><ListBucketResult><Contents><Key>FAKE-ECHO-KEY {AWS_SECRET}</Key>\
                     <Size>FAKE-ECHO-NOT-A-NUMBER {}</Size><LastModified>FAKE</LastModified>",
                    head.header("authorization").unwrap_or_default()
                );
                Some(format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/xml\r\nETag: \"e1\"\r\n\
                     {LAST_MODIFIED}Connection: close\r\n\r\n{body}",
                    body.len()
                ))
            },
            None,
        ),
        (
            "a body cut off",
            |head, _| {
                Some(format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nETag: \"e1\"\r\n{LAST_MODIFIED}\
                     x-echo-authorization: {}\r\nConnection: close\r\n\r\nFAKE-ECHO-PARTIAL {AWS_SECRET}",
                    head.header("authorization").unwrap_or_default()
                ))
            },
            Some(ErrorKind::Transient),
        ),
        ("a reset", |_, _| None, Some(ErrorKind::Transient)),
    ];
    for (i, (name, answer, get_kind)) in scenarios.into_iter().enumerate() {
        let server = Raw::start(move |mut conn| {
            if name == "a reset" {
                conn.reset();
                return;
            }
            let endpoint = conn.endpoint.clone();
            if let Some(head) = conn.request()
                && let Some(reply) = answer(&head, &endpoint)
            {
                conn.write(reply);
            }
        });
        let clock = manual_clock();
        let store = signed_s3(&server, &clock, few_retries());
        let kinds = check_every_call(name, &server, store, &format!("signed-s3-{i}"));
        if let Some(kind) = get_kind {
            assert_eq!(kind_of(&kinds, "get"), Some(kind), "{name}: {kinds:?}");
        }
        // The requests were signed with the explicit keys: what must not show did reach the wire.
        let seen = server.seen();
        assert!(
            seen.iter()
                .any(|head| head.header("authorization").is_some_and(
                    |a| a.starts_with(&format!("AWS4-HMAC-SHA256 Credential={AKID}/"))
                ) && head.header("x-amz-security-token") == Some(SESSION)),
            "{name}: {seen:?}"
        );
    }
    // The 5xx were retried by the store's policy: their retry events were captured, and clean.
    let retries = capture()
        .lines()
        .into_iter()
        .filter(|line| {
            line.target == "persia_storage::retry" && line.fields.contains("hygiene/signed-s3-")
        })
        .count();
    assert!(retries >= 4, "{retries} retry events");
    // The I/O thread's events reach the global subscriber (hyper-util's connection events): the capture is not only
    // the calling thread's.
    assert!(
        capture()
            .lines()
            .iter()
            .any(|line| line.target.starts_with("hyper_util")),
        "no event of the I/O thread was captured"
    );
    assert_capture_clean(&[]);
}

#[test]
fn a_store_signed_by_keys_of_the_environment_shows_none_of_them() {
    let server = Raw::start(|mut conn| {
        if let Some(head) = conn.request() {
            let reply = echo(403, &head, "");
            conn.write(reply);
        }
    });
    let clock = manual_clock();
    let environment = secret_environment()
        .with_var("AWS_ACCESS_KEY_ID", "FAKE-ENV-AKID-2")
        .with_var("AWS_SECRET_ACCESS_KEY", "FAKE-ENV-SECRET-3")
        .with_var("AWS_SESSION_TOKEN", "FAKE-ENV-SESSION-4");
    let options = scripted_options(&clock)
        .endpoint(server.endpoint.clone())
        .environment(environment);
    let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
    let kinds = check_every_call("environment keys", &server, store, "env-keys");
    assert_eq!(kind_of(&kinds, "get"), Some(ErrorKind::Denied));
    assert!(
        server.seen().iter().any(|head| head
            .header("authorization")
            .is_some_and(|a| a.contains("Credential=FAKE-ENV-AKID-2/"))),
        "{:?}",
        server.seen()
    );
}

#[test]
fn azure_and_gcs_errors_echoing_the_request_show_no_secret() {
    for (i, status) in [403u16, 500, 307].into_iter().enumerate() {
        let answer = move |mut conn: Conn| {
            let endpoint = conn.endpoint.clone();
            if let Some(head) = conn.request() {
                let location = format!("Location: {endpoint}/elsewhere?{SAS}\r\n");
                let reply = echo(status, &head, if status == 307 { &location } else { "" });
                conn.write(reply);
            }
        };
        for (j, (u, credentials, proof)) in [
            (
                "az://acct/cont/apps",
                Credentials::azure_sas(SAS),
                "sig=FAKE-SAS",
            ),
            (
                "az://acct/cont/apps",
                Credentials::azure_access_key(AZURE_KEY),
                "SharedKey acct:",
            ),
            (
                "gs://bucket/apps",
                Credentials::gcs_service_account_key(gcs_key("service_account", true)),
                "",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let server = Raw::start(answer);
            let clock = manual_clock();
            let options = scripted_options(&clock)
                .endpoint(server.endpoint.clone())
                .credentials(credentials)
                .retry(few_retries());
            let store = CloudStorage::open(&url(u), options).unwrap();
            let what = format!("{u} {status}");
            check_every_call(&what, &server, store, &format!("azure-gcs-{i}-{j}"));
            // The secret reached the wire (the SAS in the query, the shared-key signature): it had a chance to leak.
            let seen = server.seen();
            assert!(
                proof.is_empty()
                    || seen.iter().any(|head| head.target.contains(proof)
                        || head
                            .header("authorization")
                            .is_some_and(|a| a.starts_with(proof))),
                "{what}: {seen:?}"
            );
        }
    }
}

#[test]
fn transport_failures_and_stalls_show_no_secret() {
    capture();
    let echo_header = |head: &Head| head.header("authorization").unwrap_or_default().to_owned();
    // Stalls before the response headers, and in the body after headers that echo the request.
    let before_headers = Raw::start(|mut conn| {
        conn.request();
        conn.hold();
    });
    let mid_body = Raw::start(move |mut conn| {
        if let Some(head) = conn.request() {
            conn.write(format!(
                "HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nETag: \"e1\"\r\n{LAST_MODIFIED}x-echo-authorization: {}\r\n\
                 Connection: close\r\n\r\nFAKE-ECHO-PARTIAL {AWS_SECRET}",
                echo_header(&head)
            ));
            conn.hold();
        }
    });
    for (i, server) in [&before_headers, &mid_body].into_iter().enumerate() {
        let clock = manual_clock();
        let options = scripted_options(&clock)
            .endpoint(server.endpoint.clone())
            .credentials(aws_keys())
            .idle_timeout(Duration::from_millis(250))
            .tcp_user_timeout(false)
            .proxy(Proxy::none());
        let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
        let case = format!("stall-{i}");
        let key = key(&case);
        let traced = TracedStorage::with_clock(store, manual_clock());
        // A put reads only the response headers: it stalls on the server that sends none.
        let stalls_a_put = i == 0;
        let errors = bounded("a stalled call", Duration::from_secs(30), move || {
            let mut errors = vec![traced.get(&key).unwrap_err()];
            if stalls_a_put {
                errors.push(traced.put(&key, Bytes::from_static(b"x")).unwrap_err());
            }
            errors
        });
        let wire = wire_secrets(&server.seen());
        assert!(!wire.is_empty(), "the stalled requests were not signed");
        for err in errors {
            assert_eq!(err.kind(), ErrorKind::Transient, "{err:?}");
            let text = chain_text(&err);
            assert_clean(&case, &text, &wire);
            assert!(
                text.contains("idle timeout") || text.contains("timed out"),
                "{text}"
            );
        }
        assert_capture_clean(&wire);
    }
    // A refused connection (nothing listens): the endpoint, not a secret, is what the transport saw.
    let clock = manual_clock();
    let options = scripted_options(&clock)
        .endpoint(common::REFUSED_ENDPOINT)
        .credentials(aws_keys());
    let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
    let err = store.get(&key("refused")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Transient);
    assert_clean("a refused connection", &chain_text(&err), &[]);
    assert_capture_clean(&[]);
}

#[test]
fn a_proxy_that_echoes_its_authorization_shows_no_password() {
    capture();
    let proxy = Raw::start(|mut conn| {
        if let Some(head) = conn.request() {
            let reply = echo(
                407,
                &head,
                "Proxy-Authenticate: Basic realm=\"FAKE-ECHO-REALM\"\r\n",
            );
            conn.write(reply);
        }
    });
    let env_proxy = Raw::start(|mut conn| {
        if let Some(head) = conn.request() {
            let reply = echo(403, &head, "");
            conn.write(reply);
        }
    });
    let clock = manual_clock();
    let explicit = scripted_options(&clock)
        .endpoint("http://127.0.0.1:9")
        .credentials(aws_keys())
        .proxy(Proxy::url(format!(
            "http://FAKE-PROXY-USER:{PROXY_PASSWORD}@{}",
            proxy.authority()
        )));
    let from_environment = scripted_options(&clock)
        .endpoint("http://127.0.0.1:9")
        .credentials(aws_keys())
        .environment(secret_environment().without_var("NO_PROXY").with_var(
            "HTTP_PROXY",
            format!("http://user:{ENV_PROXY_PASSWORD}@{}", env_proxy.authority()),
        ));
    for (i, (server, options)) in [(&proxy, explicit), (&env_proxy, from_environment)]
        .into_iter()
        .enumerate()
    {
        let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
        check_every_call("a proxy", server, store, &format!("proxy-{i}"));
        let seen = server.seen();
        assert!(
            seen.iter().all(|head| head
                .header("proxy-authorization")
                .is_some_and(|a| a.starts_with("Basic "))),
            "the proxy saw no credentials: {seen:?}"
        );
    }
}

#[test]
fn credentials_fetched_from_metadata_and_container_endpoints_show_no_secret() {
    capture();
    let dir = tempfile::tempdir().unwrap();
    // IMDSv2 hands out fake temporary credentials; the store's request with them is refused with an echo.
    let imds = Raw::start(|mut conn| {
        let Some(head) = conn.request() else { return };
        let reply = match (head.method.as_str(), head.target.as_str()) {
            ("PUT", "/latest/api/token") => plain(200, "FAKE-IMDS-SESSION-TOKEN"),
            ("GET", "/latest/meta-data/iam/security-credentials/") => plain(200, "FAKE-IMDS-ROLE"),
            ("GET", _) => plain(
                200,
                r#"{"Code": "Success", "AccessKeyId": "FAKE-IMDS-AKID", "SecretAccessKey": "FAKE-IMDS-SECRET",
                    "Token": "FAKE-IMDS-TOKEN", "Expiration": "2099-01-01T00:00:00Z"}"#,
            ),
            _ => echo(400, &head, ""),
        };
        conn.write(reply);
    });
    let s3 = Raw::start(|mut conn| {
        if let Some(head) = conn.request() {
            let reply = echo(403, &head, "");
            conn.write(reply);
        }
    });
    let clock = manual_clock();
    let options = scripted_options(&clock)
        .endpoint(s3.endpoint.clone())
        .environment(
            secret_environment()
                .with_var("AWS_EC2_METADATA_SERVICE_ENDPOINT", imds.endpoint.clone()),
        );
    let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
    check_every_call("instance metadata credentials", &s3, store, "imds-ok");
    assert!(
        s3.seen().iter().any(|head| head
            .header("authorization")
            .is_some_and(|a| a.contains("Credential=FAKE-IMDS-AKID/"))),
        "{:?}",
        s3.seen()
    );
    let imds_wire = wire_secrets(&imds.seen());
    assert!(
        imds_wire.iter().any(|s| s == "FAKE-IMDS-SESSION-TOKEN"),
        "{imds_wire:?}"
    );
    assert_capture_clean(&imds_wire);

    // The metadata endpoint and a container endpoint fail with an echo of what they were sent (the container's
    // token, from its file): the credential error shows none of it.
    let token_file = dir.path().join("FAKE-TOKEN-FILE");
    std::fs::write(&token_file, "FAKE-CONTAINER-TOKEN-9").unwrap();
    for (i, status) in [500u16, 403, 400].into_iter().enumerate() {
        let failing = Raw::start(move |mut conn| {
            if let Some(head) = conn.request() {
                let reply = echo(status, &head, "");
                conn.write(reply);
            }
        });
        for (j, environment) in [
            secret_environment().with_var(
                "AWS_EC2_METADATA_SERVICE_ENDPOINT",
                failing.endpoint.clone(),
            ),
            secret_environment()
                .with_var(
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                    format!("{}/v1/credentials", failing.endpoint),
                )
                .with_var("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", &token_file),
        ]
        .into_iter()
        .enumerate()
        {
            let clock = manual_clock();
            let options = scripted_options(&clock)
                .endpoint("http://127.0.0.1:9")
                .environment(environment);
            let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
            let test = format!("creds-{i}-{j}");
            let key = key(&test);
            let traced = TracedStorage::with_clock(store, manual_clock());
            let err = bounded("a credential fetch", Duration::from_secs(30), move || {
                traced.get(&key).unwrap_err()
            });
            if status == 403 {
                // Refused where the credentials come from, the call is refused (SPEC §10.1.2, Errors).
                assert_eq!(err.kind(), ErrorKind::Denied, "{test}: {err:?}");
            }
            let wire = wire_secrets(&failing.seen());
            assert_clean(&test, &chain_text(&err), &wire);
            assert_capture_clean(&wire);
        }
        assert!(
            failing
                .seen()
                .iter()
                .any(|head| head.header("authorization") == Some("FAKE-CONTAINER-TOKEN-9")),
            "the container endpoint got no token: {:?}",
            failing.seen()
        );
    }
}

#[test]
fn successes_and_the_unsupported_warnings_trace_no_secret() {
    capture();
    // A server that stores nothing but answers every call as a success, and 501 to a conditional create.
    let server = Raw::start(|mut conn| {
        let Some(head) = conn.request() else { return };
        let reply = if head.method == "PUT" && head.header("if-none-match") == Some("*") {
            echo(501, &head, "")
        } else if head.target.contains("list-type=2") {
            plain(
                200,
                "<?xml version=\"1.0\"?><ListBucketResult><Name>bucket</Name><KeyCount>0</KeyCount>\
                 <IsTruncated>false</IsTruncated></ListBucketResult>",
            )
        } else if head.method == "GET" && head.header("range").is_some() {
            format!(
                "HTTP/1.1 206 OK\r\nContent-Length: 4\r\nContent-Range: bytes 0-3/4\r\nETag: \"e1\"\r\n{LAST_MODIFIED}\
                 Connection: close\r\n\r\ndata"
            )
        } else if head.method == "DELETE" {
            plain(204, "")
        } else {
            plain(200, "data")
        };
        conn.write(reply);
    });
    let clock = manual_clock();
    let store = signed_s3(&server, &clock, few_retries());
    let kinds = check_every_call("successes", &server, store, "successes");
    // Only the conditional create failed, as `Unsupported`, with a warning.
    assert_eq!(
        kinds,
        [("put_if_absent", ErrorKind::Unsupported)],
        "{kinds:?}"
    );
    // And a store whose options turn the conditional create off warns before any request.
    let options = scripted_options(&clock)
        .endpoint(server.endpoint.clone())
        .credentials(aws_keys())
        .conditional_put(false);
    let store = CloudStorage::open(&url("s3://bucket/apps"), options).unwrap();
    let err = store
        .put_if_absent(&key("unsupported"), Bytes::from_static(b"x"))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unsupported);
    let warnings: Vec<String> = capture()
        .lines()
        .into_iter()
        .filter(|line| line.level == tracing::Level::WARN && line.target == "persia_cloud")
        .map(|line| line.text())
        .collect();
    assert!(
        warnings.iter().any(|w| w.contains("501"))
            && warnings
                .iter()
                .any(|w| w.contains("conditional_put(false) turned it off")),
        "{warnings:?}"
    );
    assert_capture_clean(&wire_secrets(&server.seen()));
}

// ---------------------------------------------------------------------------------------------------------------------
// 4. A proptest over drawn secrets.

/// A secret: 16 to 40 characters of the base64 alphabet with an uppercase and a lowercase letter and a digit. No
/// variable name has a lowercase letter or lacks an `_` between words, and no message has such a run of 16
/// characters, so a secret found in a text came from the configuration. A `/` is drawn too: an AWS secret key often
/// has one, and redaction must not end user information at it.
fn secret() -> impl Strategy<Value = String> {
    "[A-Za-z0-9+/]{16,40}".prop_filter("mixed case and a digit", |s| {
        s.bytes().any(|b| b.is_ascii_uppercase())
            && s.bytes().any(|b| b.is_ascii_lowercase())
            && s.bytes().any(|b| b.is_ascii_digit())
    })
}

/// Variables the store reads (and one it does not), each of which can hold any text.
const VARIABLES: &[&str] = &[
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AWS_ROLE_ARN",
    "AWS_ROLE_SESSION_NAME",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_EC2_METADATA_SERVICE_ENDPOINT",
    "AWS_ENDPOINT_URL_STS",
    "AWS_EC2_METADATA_DISABLED",
    "AWS_PROFILE",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "HOME",
    "APPDATA",
    "AZURE_STORAGE_KEY",
    "AZURE_CLIENT_ID",
    "AZURE_TENANT_ID",
    "AZURE_CLIENT_SECRET",
    "AZURE_FEDERATED_TOKEN_FILE",
    "AZURE_STORAGE_SAS_TOKEN",
    "AZURE_AUTHORITY_HOST",
    "IDENTITY_ENDPOINT",
    "IDENTITY_HEADER",
    "NO_PROXY",
    "REQUEST_METHOD",
    "PERSIA_UNREAD_VARIABLE",
];

const PROXY_VARIABLES: &[&str] = &[
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
];

/// A variable's value around a secret: the secret itself, or in a URL's user information, query or fragment.
fn shaped(shape: u8, s: &str) -> String {
    match shape % 6 {
        0 => s.to_owned(),
        1 => format!("http://user:{s}@127.0.0.1:9/"),
        2 => format!("https://host.test/?sig={s}"),
        3 => format!("https://host.test/#{s}"),
        4 => format!("sv=1&sig={s}"),
        _ => format!("{s}=x&y"),
    }
}

/// A proxy's value around a secret, always in its user information, query or fragment (its host is shown, SPEC
/// §10.1.2).
fn proxy_shaped(shape: u8, s: &str) -> String {
    match shape % 6 {
        0 => format!("http://user:{s}@proxy.test:3128"),
        1 => format!("socks5://user:{s}@proxy.test:1080"),
        2 => format!("http://user:{s}@proxy.test:3128/path"),
        3 => format!("http://proxy.test:3128/?{s}"),
        4 => format!("http://user:{s}%zz@proxy.test"),
        _ => format!("https://{s}@proxy.test"),
    }
}

#[derive(Debug, Clone)]
enum Drawn {
    None,
    Aws(String, String, Option<String>),
    GcsKey(u8, String),
    GcsFile(String),
    AzureKey(String),
    AzureSas(u8, String),
    AzureClientSecret(String),
    Managed(String),
}

impl Drawn {
    fn credentials(&self) -> Option<Credentials> {
        Some(match self {
            Self::None => return None,
            Self::Aws(id, secret, token) => {
                let keys = Credentials::aws_keys(id, secret);
                match token {
                    Some(token) => keys.aws_session_token(token),
                    None => keys,
                }
            }
            Self::GcsKey(kind, s) => {
                let kind = ["service_account", "authorized_user", "external_account"]
                    [usize::from(*kind % 3)];
                Credentials::gcs_service_account_key(format!(
                    r#"{{"type": "{kind}", "private_key": "{s}", "client_email": "a@b.c", "disable_oauth": true}}"#
                ))
            }
            Self::GcsFile(s) => {
                Credentials::gcs_credentials_file(format!("/nonexistent/{s}/key.json"))
            }
            Self::AzureKey(s) => Credentials::azure_access_key(s),
            Self::AzureSas(shape, s) => Credentials::azure_sas(shaped(*shape, s)),
            Self::AzureClientSecret(s) => Credentials::azure_client_secret("tenant", "client", s),
            Self::Managed(s) => Credentials::azure_managed_identity(Some(s.clone())),
        })
    }
}

fn drawn_credentials() -> impl Strategy<Value = Drawn> {
    prop_oneof![
        Just(Drawn::None),
        (secret(), secret(), proptest::option::of(secret()))
            .prop_map(|(a, b, c)| Drawn::Aws(a, b, c)),
        (any::<u8>(), secret()).prop_map(|(k, s)| Drawn::GcsKey(k, s)),
        secret().prop_map(Drawn::GcsFile),
        secret().prop_map(Drawn::AzureKey),
        (any::<u8>(), secret()).prop_map(|(k, s)| Drawn::AzureSas(k, s)),
        secret().prop_map(Drawn::AzureClientSecret),
        secret().prop_map(Drawn::Managed),
    ]
}

#[derive(Debug, Clone)]
struct Case {
    url: u8,
    credentials: Drawn,
    /// A session token on whatever credentials were drawn (refused unless AWS keys).
    token: Option<String>,
    variables: Vec<(usize, u8, String)>,
    proxies: Vec<(usize, u8, String)>,
    proxy_option: Option<(u8, String)>,
    endpoint: Option<(u8, String)>,
}

fn case() -> impl Strategy<Value = Case> {
    (
        any::<u8>(),
        drawn_credentials(),
        proptest::option::weighted(0.15, secret()),
        proptest::collection::vec((0..VARIABLES.len(), any::<u8>(), secret()), 0..6),
        proptest::collection::vec((0..PROXY_VARIABLES.len(), any::<u8>(), secret()), 0..2),
        proptest::option::of((any::<u8>(), secret())),
        proptest::option::of((any::<u8>(), secret())),
    )
        .prop_map(
            |(url, credentials, token, variables, proxies, proxy_option, endpoint)| Case {
                url,
                credentials,
                token,
                variables,
                proxies,
                proxy_option,
                endpoint,
            },
        )
}

impl Case {
    /// Every secret the case configures.
    fn secrets(&self) -> Vec<String> {
        let mut secrets: Vec<String> = match &self.credentials {
            Drawn::None => Vec::new(),
            Drawn::Aws(a, b, c) => [Some(a.clone()), Some(b.clone()), c.clone()]
                .into_iter()
                .flatten()
                .collect(),
            Drawn::GcsKey(_, s)
            | Drawn::GcsFile(s)
            | Drawn::AzureKey(s)
            | Drawn::AzureSas(_, s)
            | Drawn::AzureClientSecret(s)
            | Drawn::Managed(s) => vec![s.clone()],
        };
        secrets.extend(self.token.clone());
        secrets.extend(self.variables.iter().map(|(_, _, s)| s.clone()));
        secrets.extend(self.proxies.iter().map(|(_, _, s)| s.clone()));
        secrets.extend(self.proxy_option.iter().map(|(_, s)| s.clone()));
        secrets.extend(self.endpoint.iter().map(|(_, s)| s.clone()));
        secrets
    }

    fn options(&self) -> CloudOptions {
        let environment = self
            .variables
            .iter()
            .fold(Environment::empty(), |e, (i, shape, s)| {
                e.with_var(VARIABLES[*i], shaped(*shape, s))
            });
        let environment = self.proxies.iter().fold(environment, |e, (i, shape, s)| {
            e.with_var(PROXY_VARIABLES[*i], proxy_shaped(*shape, s))
        });
        let mut options = CloudOptions::new().environment(environment);
        if let Some(mut credentials) = self.credentials.credentials() {
            if let Some(token) = &self.token {
                credentials = credentials.aws_session_token(token);
            }
            options = options.credentials(credentials);
        }
        if let Some((shape, s)) = &self.proxy_option {
            options = options.proxy(Proxy::url(proxy_shaped(*shape, s)));
        }
        if let Some((shape, s)) = &self.endpoint {
            // Never in the path: an endpoint's path is shown (SPEC §10.1.2) unless it equals a configured secret.
            options = options.endpoint(match shape % 4 {
                0 => format!("https://u:{s}@s3.test"),
                1 => format!("https://s3.test/?X-Amz-Signature={s}"),
                2 => format!("https://s3.test/#{s}"),
                _ => "https://s3.test:9000/base".to_owned(),
            });
        }
        options
    }

    fn url(&self) -> CloudUrl {
        url([
            "s3://bucket/apps",
            "gs://bucket/apps",
            "az://acct/cont/apps",
        ][usize::from(self.url % 3)])
    }
}

fn proptest_config() -> ProptestConfig {
    let mut config = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = 96;
    }
    config
}

proptest! {
    #![proptest_config(proptest_config())]

    #[test]
    fn no_drawn_secret_reaches_the_options_debug_an_open_error_or_the_store_debug(case in case()) {
        let secrets = case.secrets();
        let options = case.options();
        let shown = format!("{options:?} {options:#?}");
        prop_assert!(leaks(&shown, &secrets).is_empty(), "CloudOptions leaks {:?}: {}", leaks(&shown, &secrets), shown);
        let text = match CloudStorage::open(&case.url(), options) {
            Ok(store) => format!("{store:?} {store:#?}"),
            Err(err) => chain_text(&err),
        };
        prop_assert!(leaks(&text, &secrets).is_empty(), "leaks {:?}: {}", leaks(&text, &secrets), text);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 5. persia-storage: a refused CloudUrl.

#[test]
fn a_refused_cloud_url_never_shows_its_user_information_or_query() {
    // SPEC §10.2: a refused URL is quoted with its user information, and everything from its first `?` or `#`,
    // replaced by `<redacted>`.
    for text in [
        "s3://AKID:FAKE-SECRET@bucket/p?sig=FAKE-SAS",
        "AKID:FAKE-SECRET@bucket/p?sig=FAKE-SAS",
        "S3://AKID:FAKE-SECRET@bucket/p#FAKE-FRAG",
        "s3://AKID:FAKE-SECRET@bucket/p",
        "s3://AKID:FAKE-SECRET@bucket",
        "AKID:FAKE-SECRET@bucket",
        "gs://FAKE-TOKEN@bucket/p",
        "az://acct:FAKE-SECRET@acct/cont/p?sv=1&sig=FAKE-SAS",
        "az://acct/cont/p?sv=2021-08-06&sig=FAKE-SAS",
        "s3://AKID:FAKE-SE?CRET@bucket",
        "s3://a@b:FAKE-SECRET@bucket/p",
        "https://acct.blob.core.windows.net/cont?sv=1&sig=FAKE-SAS",
        "memory://u:FAKE-SECRET@x",
        "?sig=FAKE-SAS",
        "#FAKE-FRAG",
        "s3://bucket/p%3F?sig=FAKE-SAS",
        "s3://bucket/p?sig=FAKE-SAS@x",
    ] {
        let err = CloudUrl::parse(text).unwrap_err();
        let shown = chain_text(&err);
        assert_clean(text, &shown, &[]);
        assert!(shown.contains("<redacted>"), "{text}: {shown}");
        assert!(!err.url.contains(['?', '#']), "{text}: {shown}");
    }
}

#[test]
fn a_refused_cloud_url_with_a_slash_in_its_password_never_shows_it() {
    // An AWS secret access key has `/` in it more often than not; pasted into a URL's user information it must not
    // reach the error (SPEC §10.2).
    let err = CloudUrl::parse("s3://AKIDEXAMPLE:FAKE/SECRET+KEY/x@bucket/db").unwrap_err();
    assert_clean("CloudUrl error", &chain_text(&err), &[]);
}

// ---------------------------------------------------------------------------------------------------------------------
// The harness itself: the checks above must be able to fail.

#[test]
fn the_checks_catch_what_they_look_for() {
    let head = Head {
        method: "GET".to_owned(),
        target: "/bucket/k?sv=1&sig=abc%2Bdef".to_owned(),
        headers: vec![(
            "Authorization".to_owned(),
            "AWS4-HMAC-SHA256 Credential=X/20261224/eu-west-1/s3/aws4_request, SignedHeaders=host, \
             Signature=0123456789abcdef"
                .to_owned(),
        )],
    };
    let wire = wire_secrets(std::slice::from_ref(&head));
    assert!(wire.iter().any(|s| s == "0123456789abcdef"), "{wire:?}");
    assert!(wire.iter().any(|s| s == "sv=1&sig=abc%2Bdef"), "{wire:?}");
    // An echo of the request is caught by the fixed needles and by the recorded ones alone.
    let echoed = echo(403, &head, "");
    assert!(leaks(&echoed, &[]).contains(&"FAKE".to_owned()));
    let unmarked = echoed
        .replace("FAKE", "")
        .replace("AWS4-HMAC-SHA256", "")
        .replace("Signature=", "");
    assert!(
        leaks(&unmarked, &wire).contains(&"0123456789abcdef".to_owned()),
        "{unmarked}"
    );
    // The capture is the process's: an event of another thread reaches it.
    capture();
    thread::spawn(|| tracing::trace!(marker = "hygiene-self-check", "from another thread"))
        .join()
        .unwrap();
    assert!(
        capture()
            .texts()
            .iter()
            .any(|line| line.contains("hygiene-self-check")),
        "the global capture missed another thread's event"
    );
}
