//! TLS, API keys and client certificates on the binary (SPEC §12.3, §12.2 "Load limits" and "Health", §14; ROADMAP
//! 13.0.11; ADR-0080): what `tests/grpc/security.rs` shows in process and `tests/cli.rs` one call at a time, shown
//! through the flags of a real process under what only the binary has: concurrent clients, a stop, a kill, and
//! the real seconds of its two timers.
//!
//! - Under load: clients with the TEST credentials write and read beside clients that lack one of them, a peer of
//!   another CA, a cleartext peer and a prober with nothing; then the file is exactly what the valid writers were
//!   answered, and the log holds no key and no record of the TLS library.
//! - A stop: writers and `Put` streams that are still sending over TLS when SIGTERM comes, a peer that finished its
//!   handshake and never spoke; and, in a test of its own, peers in the middle of their handshakes under a stop that
//!   readers hold open.
//! - A kill: `kill -9` under writers over TLS, and a restart with the same flags.
//! - Handshakes that never finish against `--max-connections` and the health checks' reserve, in real time: the
//!   reserve's second and the silent peer's ten.
//!
//! Every certificate and key is a TEST one (`tests/fixtures/tls`, `tests/support`): public, in the repository, and
//! a credential of nothing. The writers, their check after a restart and the streams that never end are those of
//! `in_flight` and `stop`, over a TLS channel.

use std::future::Future;
use std::io::Read as _;
use std::io::Write as _;
use std::net::TcpStream;
use std::sync::atomic::AtomicBool;

use support::tls::{self, Peer};
use support::{
    RESERVE_LIFETIME, TEST_KEY, TEST_KEY_ENTRY, UNKNOWN_TEST_KEY, on_the_reserve, with_key,
};
use tokio::task::JoinHandle;

use super::in_flight::{
    CLOSING, WRITERS, Written, carrying, endings, held_to_what_was_told, started_with, told,
    wait_for_answers, wait_for_the_signal, writing,
};
use super::load::{ATTEMPTS, assert_refused_for_the_reserve};
use super::stop::{endless_stream, texted};
use super::*;

/// What a server of these scenarios asks of a peer (SPEC §12.3). Each serves TLS with the TEST server's
/// certificate and asks every call for the TEST key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    /// A key: `--tls-cert`, `--tls-key`, `--api-keys-file`.
    Keys,
    /// A key and a client certificate of the TEST CA: `--tls-client-ca` beside them.
    Both,
}

impl Asked {
    /// What a client presents in its handshake to be served: the TEST client's certificate where one is asked.
    pub(super) fn identity(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Keys => None,
            Self::Both => Some(tls::CLIENT),
        }
    }

    /// The security of round `round` of a loop: both kinds, the stricter first.
    fn of_round(round: u64) -> Self {
        if round.is_multiple_of(2) {
            Self::Both
        } else {
            Self::Keys
        }
    }
}

/// A key file in `dir` that holds the entry of the TEST key, a comment and an empty line: the one `tests/cli.rs`
/// writes.
pub(super) fn key_file(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("test-api-keys");
    let text = format!(
        "# TEST: the digest of a key of the tests, a credential of nothing\n\n{TEST_KEY_ENTRY}\n"
    );
    std::fs::write(&path, text).unwrap();
    path
}

/// A server over the database at `path` that asks for `asked`, with the flags `more` after those. Its key file is
/// written beside the database; a restart writes the same file again.
pub(super) fn secured(path: &Path, asked: Asked, more: &[&str], context: &str) -> Server {
    let keys = key_file(path.parent().unwrap());
    let (cert, key, ca) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
        tls::fixture_path(tls::CA),
    );
    let mut flags = vec![
        "--tls-cert",
        cert.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
        "--api-keys-file",
        keys.to_str().unwrap(),
    ];
    if asked == Asked::Both {
        flags.extend(["--tls-client-ca", ca.to_str().unwrap()]);
    }
    flags.extend(more);
    started_with(path, &flags, context)
}

/// A server over the database at `path` that serves TLS and authenticates nobody, with the flags `more` after its
/// two.
fn unauthenticated(path: &Path, more: &[&str], context: &str) -> Server {
    let (cert, key) = (
        tls::fixture_path(tls::SERVER.0),
        tls::fixture_path(tls::SERVER.1),
    );
    let mut flags = vec![
        "--tls-cert",
        cert.to_str().unwrap(),
        "--tls-key",
        key.to_str().unwrap(),
    ];
    flags.extend(more);
    started_with(path, &flags, context)
}

/// A client over TLS that presents `identity`, connected on the runtime that polls this: a channel's connection is
/// a task of the runtime it was made on, and the clients of a load run on threads of their own.
async fn over_tls(
    addr: SocketAddr,
    identity: Option<(&str, &str)>,
) -> Result<Client, tonic::transport::Error> {
    Ok(Client::new(tls::endpoint(addr, identity)?.connect().await?))
}

/// How a client that must be served reaches its server: over TLS with what the server asks for, or in cleartext
/// with nothing, to a server that asks for nothing.
#[derive(Clone, Copy)]
struct Reach {
    addr: SocketAddr,
    asked: Option<Asked>,
}

impl Reach {
    /// A connection of the client's own.
    async fn client(self) -> Client {
        match self.asked {
            Some(asked) => over_tls(self.addr, asked.identity()).await.unwrap(),
            None => connect(self.addr).await.unwrap(),
        }
    }

    /// The key its calls carry, for a server that asks for one.
    fn key(self) -> Option<&'static str> {
        self.asked.map(|_| TEST_KEY)
    }

    fn request<T>(self, message: T) -> tonic::Request<T> {
        carrying(message, self.key())
    }
}

/// `future` on `runtime`, which must end within [`LIMIT`]: a wait that would hang a test fails it instead.
#[track_caller]
pub(super) fn bounded<F: Future>(
    runtime: &tokio::runtime::Runtime,
    future: F,
    context: &str,
) -> F::Output {
    let ended = runtime.block_on(async { tokio::time::timeout(LIMIT, future).await });
    // Not a closure: it would report this line instead of the caller's.
    let Ok(output) = ended else {
        panic!("{context}: no answer within {LIMIT:?}");
    };
    output
}

/// What a task of `runtime` returned, once it has ended: a task that failed fails the test with its message.
#[track_caller]
fn joined<T>(
    runtime: &tokio::runtime::Runtime,
    task: JoinHandle<T>,
    what: &str,
    context: &str,
) -> T {
    match bounded(runtime, task, context) {
        Ok(output) => output,
        Err(failed) => panic!("{context}: {what} failed: {failed}"),
    }
}

/// A status of a call that was refused for its credentials (SPEC §12.3): the service's own, `UNAUTHENTICATED` as
/// `PERSIA_UNAUTHENTICATED`, with a request id the server made, and nothing of a key.
#[track_caller]
pub(super) fn assert_unauthenticated(status: &Status, context: &str) {
    assert!(answered(status), "{context}: {status:?}");
    assert_eq!(
        status.code(),
        Code::Unauthenticated,
        "{context}: {status:?}"
    );
    assert_eq!(
        error_code(status),
        Some("PERSIA_UNAUTHENTICATED"),
        "{context}: {status:?}"
    );
    let id = request_id(status.metadata()).unwrap();
    assert!(is_generated(&id), "{context}: {status:?}");
    assert!(
        !format!("{status:?}").contains("TEST-KEY"),
        "{context}: {status:?}"
    );
}

/// The clean stop of SPEC §14, read from an exit status and a whole log: status 0, the stop's two lines, no panic,
/// and every connection ended before the bound.
#[track_caller]
pub(super) fn assert_clean_stop(exit: ExitStatus, log: &str, context: &str) {
    assert_eq!(exit.code(), Some(0), "{context}: {log}");
    assert!(
        log.contains("SIGTERM") && log.contains("stopped"),
        "{context}: {log}"
    );
    assert!(!log.contains("panicked"), "{context}: {log}");
    assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
}

/// SPEC §12.3: the server never writes a key, at any level, nor a digest of its key file, and the TLS library's
/// own records are not written. Every key and every header these scenarios send holds `TEST-KEY`.
#[track_caller]
pub(super) fn assert_no_secret_in(log: &str, context: &str) {
    let digest = TEST_KEY_ENTRY.strip_prefix("sha256:").unwrap();
    for held in ["TEST-KEY", digest, "rustls"] {
        let lines: Vec<&str> = log
            .lines()
            .filter(|line| line.contains(held))
            .take(3)
            .collect();
        assert!(
            lines.is_empty(),
            "{context}: {held:?} is in the server's log: {lines:?}"
        );
    }
}

/// What one client that must be served was answered.
#[derive(Default)]
struct Served {
    /// The ids of the documents of every `Put` it was answered.
    put: BTreeSet<String>,
    calls: usize,
    /// The newest `manifest_seq` an answer carried.
    newest: u64,
    /// Its slowest call, for the report: how long the answer took, and which call it was.
    slowest: (Duration, String),
}

impl Served {
    /// An answer to the call `call`, sent at `sent`, as a server with no security gives it (SPEC §12.2): a request
    /// id the server made, and a `manifest_seq` no older than the one before on this connection.
    fn answer<T>(
        &mut self,
        call: &str,
        sent: Instant,
        response: &tonic::Response<T>,
        seq: u64,
        context: &str,
    ) {
        let took = sent.elapsed();
        let id = request_id(response.metadata())
            .unwrap_or_else(|| panic!("{context}: {call}: an answer without a request id"));
        assert!(
            is_generated(&id),
            "{context}: {call}: the request id {id:?}"
        );
        assert!(
            seq >= self.newest,
            "{context}: {call}: manifest_seq went back from {} to {seq}",
            self.newest
        );
        self.newest = seq;
        self.calls += 1;
        if took > self.slowest.0 {
            // Who called: the last part of its context.
            let who = context.rsplit(": ").next().unwrap_or(context);
            self.slowest = (took, format!("{who}: {call}"));
        }
    }
}

/// The steps of one writer of the load: three `Put` streams, each followed by a `Get`, then a `Commit`, four times
/// over.
const STEPS: u64 = 16;

/// One writer that must be served, on a connection of its own, for its collection `w{me}`: [`STEPS`] steps, a
/// `Put` stream of one to three messages of 1 to 16 documents and a `Get` of its last document on the same
/// connection, a `Commit` at every fourth. Every call is answered OK, or the test fails.
async fn writes(reach: Reach, me: u64, mut rng: Rng, context: String) -> Served {
    let context = format!("{context}: writer {me}");
    let mut client = reach.client().await;
    let collection = format!("w{me}");
    let mut served = Served::default();
    for n in 0..STEPS {
        let sent = Instant::now();
        if n % 4 == 3 {
            let committed = client
                .commit(reach.request(proto::CommitRequest {}))
                .await
                .unwrap_or_else(|status| panic!("{context}: Commit at step {n}: {status:?}"));
            let seq = committed.get_ref().manifest_seq;
            served.answer("Commit", sent, &committed, seq, &context);
            continue;
        }
        let mut ids = Vec::new();
        let messages: Vec<proto::PutRequest> = (0..=rng.below(3))
            .map(|message| {
                let documents = (0..=rng.below(16)).map(|document| {
                    let id = format!("s{n}m{message}d{document}");
                    ids.push(id.clone());
                    bare(&id)
                });
                putting(&collection, documents.collect())
            })
            .collect();
        let put = client
            .put(reach.request(support::sent(messages)))
            .await
            .unwrap_or_else(|status| panic!("{context}: Put at step {n}: {status:?}"));
        served.answer("Put", sent, &put, put.get_ref().manifest_seq, &context);
        let last = ids.last().unwrap().clone();
        let sent = Instant::now();
        let got = client
            .get(reach.request(getting(&collection, &last)))
            .await
            .unwrap_or_else(|status| panic!("{context}: Get at step {n}: {status:?}"));
        assert_eq!(
            got.get_ref().document_json,
            Some(bare(&last)),
            "{context}: the Get after the Put of step {n}"
        );
        served.answer("Get", sent, &got, got.get_ref().manifest_seq, &context);
        served.put.extend(ids);
    }
    served
}

/// The fewest calls of a reader of the load, which then calls on until the writers have ended.
const READS: u64 = 16;

/// One reader that must be served, on a connection of its own: `Stats` and a `Search` for every document of a
/// writer's collection in turn, until `done` and for at least [`READS`] calls. Every call is answered OK; a search
/// finds only documents of that collection's writer, and never fewer than the search before it found there, since
/// nothing is deleted.
async fn reads(reach: Reach, me: u64, done: Arc<AtomicBool>, context: String) -> Served {
    let context = format!("{context}: reader {me}");
    let mut client = reach.client().await;
    let mut served = Served::default();
    let mut found: BTreeMap<u64, usize> = BTreeMap::new();
    let mut n = 0_u64;
    while n < READS || !done.load(Ordering::SeqCst) {
        let sent = Instant::now();
        if n.is_multiple_of(2) {
            let stats = client
                .stats(reach.request(proto::StatsRequest {}))
                .await
                .unwrap_or_else(|status| panic!("{context}: Stats {n}: {status:?}"));
            served.answer(
                "Stats",
                sent,
                &stats,
                stats.get_ref().manifest_seq,
                &context,
            );
        } else {
            let writer = (n / 2 + me) % WRITERS;
            let request = searching(&format!("w{writer}"), EVERY_DOCUMENT, 0);
            let response = client
                .search(reach.request(request))
                .await
                .unwrap_or_else(|status| panic!("{context}: Search {n} of w{writer}: {status:?}"));
            let seq = response.get_ref().manifest_seq;
            served.answer("Search", sent, &response, seq, &context);
            let ids = hit_ids(&response.get_ref().response_json);
            assert!(
                ids.iter().all(|id| id.starts_with('s')),
                "{context}: w{writer} holds a document no writer put: {ids:?}"
            );
            let before = found.insert(writer, ids.len()).unwrap_or(0);
            assert!(
                ids.len() >= before,
                "{context}: a search of w{writer} found {} documents after one that found {before}",
                ids.len()
            );
        }
        n += 1;
    }
    served
}

/// Creates the writers' collections, `w0` to the last writer's, through a client that is served.
async fn collections_for_the_writers(reach: Reach, context: &str) {
    let mut client = reach.client().await;
    for me in 0..WRITERS {
        client
            .create_collection(reach.request(named(&format!("w{me}"))))
            .await
            .unwrap_or_else(|status| panic!("{context}: creating w{me}: {status:?}"));
    }
}

/// What a client that is served reads once the load has ended: the listing, and the ids a `Search` for every
/// document finds in each collection, sorted.
async fn read_at_the_end(reach: Reach, context: &str) -> BTreeMap<String, Vec<String>> {
    let mut client = reach.client().await;
    let listed = client
        .list_collections(reach.request(listing(0)))
        .await
        .unwrap_or_else(|status| panic!("{context}: ListCollections: {status:?}"));
    let mut held = BTreeMap::new();
    for name in listed.into_inner().names {
        let found = client
            .search(reach.request(searching(&name, EVERY_DOCUMENT, 0)))
            .await
            .unwrap_or_else(|status| panic!("{context}: Search of {name}: {status:?}"));
        held.insert(name, hit_ids(&found.into_inner().response_json));
    }
    held
}

/// What the clients that must be served were answered.
struct Load {
    /// Each writer's answers, by its number.
    wrote: Vec<Served>,
    /// The calls the readers were answered.
    read: usize,
    /// The slowest call of any of them: how long its answer took, and which call it was.
    slowest: (Duration, String),
    at_the_end: BTreeMap<String, Vec<String>>,
}

impl Load {
    fn documents(&self) -> usize {
        self.wrote.iter().map(|served| served.put.len()).sum()
    }

    fn calls(&self) -> usize {
        self.read + self.wrote.iter().map(|served| served.calls).sum::<usize>()
    }
}

/// The clients that must be served, to their end: the writers' collections, [`WRITERS`] writers and two readers at
/// once, each on a connection of its own, and a last read of everything. `done` is set when the writers have
/// ended, also when one of them failed: every loop that runs beside them ends then. What each writer sends is
/// drawn from `seed` and `stream` alone, so two runs send the same.
fn served_load(
    runtime: &tokio::runtime::Runtime,
    reach: Reach,
    stream: u64,
    done: &Arc<AtomicBool>,
    context: &str,
) -> Load {
    bounded(
        runtime,
        collections_for_the_writers(reach, context),
        context,
    );
    let writers: Vec<_> = (0..WRITERS)
        .map(|me| {
            let rng = Rng::new(seed(), (stream << 8) | me);
            runtime.spawn(writes(reach, me, rng, context.to_owned()))
        })
        .collect();
    let readers: Vec<_> = (0..2)
        .map(|me| runtime.spawn(reads(reach, me, Arc::clone(done), context.to_owned())))
        .collect();
    let wrote: Vec<_> = writers
        .into_iter()
        .map(|writer| bounded(runtime, writer, context))
        .collect();
    done.store(true, Ordering::SeqCst);
    let wrote: Vec<Served> = wrote
        .into_iter()
        .map(|ended| ended.unwrap_or_else(|failed| panic!("{context}: a writer failed: {failed}")))
        .collect();
    let readers: Vec<Served> = readers
        .into_iter()
        .map(|reader| joined(runtime, reader, "a reader", context))
        .collect();
    let slowest = wrote.iter().chain(&readers).map(|served| &served.slowest);
    let slowest = slowest.max().cloned().unwrap_or_default();
    let at_the_end = bounded(runtime, read_at_the_end(reach, context), context);
    Load {
        wrote,
        read: readers.iter().map(|served| served.calls).sum(),
        slowest,
        at_the_end,
    }
}

/// What a client that must be refused lacks. With `--tls-client-ca` each of the first three presents the TEST
/// client's certificate, so its key is all it lacks.
#[derive(Clone, Copy, Debug)]
enum Lacking {
    /// No `authorization` header.
    Key,
    /// A key the server does not hold.
    KnownKey,
    /// A header that holds the server's key and is not `Bearer`, one space and a key (SPEC §12.3).
    WellFormedHeader,
    /// No client certificate, with the server's key.
    Certificate,
}

impl Lacking {
    /// `message` as this client sends its call `n`.
    fn dressed<T>(self, message: T, n: u64) -> tonic::Request<T> {
        match self {
            Self::Key => tonic::Request::new(message),
            Self::KnownKey => with_key(message, UNKNOWN_TEST_KEY),
            Self::Certificate => with_key(message, TEST_KEY),
            Self::WellFormedHeader => malformed(message, n),
        }
    }
}

/// `message` with an `authorization` header of another form than the one the server takes, the form of call `n`:
/// another scheme, two spaces, a space after the key, no scheme, a key of 31 characters, and two headers that are
/// each the right one. Every form holds the server's key, or its start.
fn malformed<T>(message: T, n: u64) -> tonic::Request<T> {
    let short: String = TEST_KEY.chars().take(31).collect();
    let (value, twice) = match n % 6 {
        0 => (format!("Basic {TEST_KEY}"), false),
        1 => (format!("Bearer  {TEST_KEY}"), false),
        2 => (format!("Bearer {TEST_KEY} "), false),
        3 => (TEST_KEY.to_owned(), false),
        4 => (format!("Bearer {short}"), false),
        _ => (format!("Bearer {TEST_KEY}"), true),
    };
    let mut request = tonic::Request::new(message);
    let value: tonic::metadata::MetadataValue<_> = value.parse().unwrap();
    if twice {
        request
            .metadata_mut()
            .append("authorization", value.clone());
    }
    request.metadata_mut().append("authorization", value);
    request
}

/// Call `n` of a client that must be refused: every kind of call in turn, each of which would change or read
/// something if it ran. A `Put` into the first writer's collection, a create, a `Commit`, a `Stats`, a `Search`, a
/// `Delete` of the first document the first writer puts, and a drop of the second writer's collection.
async fn refused_call(client: &mut Client, lacking: Lacking, n: u64) -> Result<(), Status> {
    match n % 7 {
        0 => {
            let message = putting("w0", vec![bare(&format!("refused-{lacking:?}-{n}"))]);
            let stream = lacking.dressed(support::sent(vec![message]), n);
            client.put(stream).await.map(drop)
        }
        1 => {
            let create = named(&format!("refused-{lacking:?}-{n}").to_lowercase());
            client
                .create_collection(lacking.dressed(create, n))
                .await
                .map(drop)
        }
        2 => {
            let commit = lacking.dressed(proto::CommitRequest {}, n);
            client.commit(commit).await.map(drop)
        }
        3 => {
            let stats = lacking.dressed(proto::StatsRequest {}, n);
            client.stats(stats).await.map(drop)
        }
        4 => {
            let request = searching("w0", EVERY_DOCUMENT, 0);
            client.search(lacking.dressed(request, n)).await.map(drop)
        }
        5 => {
            let delete = lacking.dressed(deleting("w0", "s0m0d0"), n);
            client.delete(delete).await.map(drop)
        }
        _ => {
            let dropped = lacking.dressed(dropping("w1"), n);
            client.drop_collection(dropped).await.map(drop)
        }
    }
}

/// The fewest calls of a client that must be refused: every kind of call with every form of header.
const REFUSALS: u64 = 42;

/// The calls in a row that one connection may have refused for its credentials before each further one waits a
/// second (SPEC §12.3 "What authentication bounds").
pub(super) const REFUSED_AT_ONCE: u64 = 16;

/// A client that must be refused, on connections that present `identity`: its calls in a loop until `done`, and at
/// least [`REFUSALS`] of them. Each is refused by the service for its credentials. Returns how many. It connects
/// again after every [`REFUSED_AT_ONCE`]: the load is the refusals, not the wait that comes after them.
async fn refused_calls(
    addr: SocketAddr,
    identity: Option<(&'static str, &'static str)>,
    lacking: Lacking,
    done: Arc<AtomicBool>,
    context: String,
) -> u64 {
    let context = format!("{context}: the client that lacks {lacking:?}");
    let mut client = over_tls(addr, identity)
        .await
        .unwrap_or_else(|err| panic!("{context}: its handshake failed: {err:?}"));
    let mut n = 0;
    while n < REFUSALS || !done.load(Ordering::SeqCst) {
        if n > 0 && n % REFUSED_AT_ONCE == 0 {
            client = over_tls(addr, identity).await.unwrap_or_else(|err| {
                panic!("{context}: its handshake {n} calls on failed: {err:?}")
            });
        }
        match refused_call(&mut client, lacking, n).await {
            Ok(()) => panic!("{context}: its call {n} was served"),
            Err(status) => assert_unauthenticated(&status, &format!("{context}, call {n}")),
        }
        n += 1;
    }
    n
}

/// A peer the server must serve nothing.
#[derive(Clone, Copy, Debug)]
enum Stranger {
    /// It presents the certificate of the other TEST CA, which `--tls-client-ca` does not name.
    OfAnotherCa,
    /// It speaks cleartext to the TLS port.
    InCleartext,
}

/// The fewest connections of a [`Stranger`].
const STRANGERS: u64 = 8;

/// A stranger that connects in a loop until `done`, at least [`STRANGERS`] times, and on each connection it gets
/// calls `Stats` with the server's key. Its handshake fails, or its call ends with a status of its own transport:
/// never one of the service's (SPEC §12.3). Returns its connections, and how many of them ended in the handshake.
async fn shut_out(
    addr: SocketAddr,
    stranger: Stranger,
    done: Arc<AtomicBool>,
    context: String,
) -> (u64, u64) {
    let context = format!("{context}: the peer {stranger:?}");
    let (mut n, mut handshakes) = (0, 0);
    while n < STRANGERS || !done.load(Ordering::SeqCst) {
        let connected = match stranger {
            Stranger::OfAnotherCa => over_tls(addr, Some(tls::OTHER_CLIENT)).await,
            Stranger::InCleartext => connect(addr).await,
        };
        match connected {
            Err(_) => handshakes += 1,
            Ok(mut client) => {
                let call = client
                    .stats(with_key(proto::StatsRequest {}, TEST_KEY))
                    .await;
                let Err(status) = call else {
                    panic!("{context}: its call on connection {n} was served");
                };
                assert!(
                    !answered(&status) && error_code(&status).is_none(),
                    "{context}: the service answered its call on connection {n}: {status:?}"
                );
            }
        }
        n += 1;
    }
    (n, handshakes)
}

/// The fewest rounds of the prober.
const PROBES: u64 = 4;

/// A prober with no certificate and no key (SPEC §12.2 "Health", §12.3): in a loop until `done`, at least
/// [`PROBES`] times, a new TLS connection that asks `/livez` and `/readyz` over HTTP/1.1, each answered 200. Every
/// other round offers `http/1.1` in its handshake, the others no protocol. Returns the rounds.
async fn probes(addr: SocketAddr, done: Arc<AtomicBool>, context: String) -> u64 {
    let mut n = 0;
    while n < PROBES || !done.load(Ordering::SeqCst) {
        let peer = Peer {
            alpn: if n.is_multiple_of(2) {
                Vec::new()
            } else {
                vec!["http/1.1"]
            },
            ..Peer::default()
        };
        let mut stream = peer
            .connect(addr)
            .await
            .unwrap_or_else(|err| panic!("{context}: the handshake of probe {n} failed: {err}"));
        for path in ["/livez", "/readyz"] {
            let status = tokio::time::timeout(LIMIT, tls::get(&mut stream, path))
                .await
                .unwrap_or_else(|_| panic!("{context}: probe {n} of {path} was not answered"));
            assert_eq!(status, 200, "{context}: probe {n} of {path}");
        }
        n += 1;
    }
    n
}

/// The clients of [`under_load`] that the server must not serve, each a task of `runtime` that runs until `done`:
/// its name, and how many calls or connections it made.
type Unserved = Vec<(&'static str, JoinHandle<u64>)>;

/// Starts the clients that must be refused, beside the load: with the certificate the server asks for, one with
/// no key, one with an unknown key and one with headers of another form; a cleartext peer; and with
/// `--tls-client-ca`, one with the key and no certificate, and one of another CA.
fn refused_beside(
    runtime: &tokio::runtime::Runtime,
    addr: SocketAddr,
    asked: Asked,
    done: &Arc<AtomicBool>,
    context: &str,
) -> Unserved {
    let refused = |identity, lacking| {
        let (done, context) = (Arc::clone(done), context.to_owned());
        runtime.spawn(refused_calls(addr, identity, lacking, done, context))
    };
    let stranger = |kind| {
        let (done, context) = (Arc::clone(done), context.to_owned());
        runtime.spawn(async move { shut_out(addr, kind, done, context).await.0 })
    };
    let certified = asked.identity();
    let mut clients = vec![
        ("no key", refused(certified, Lacking::Key)),
        ("an unknown key", refused(certified, Lacking::KnownKey)),
        (
            "a malformed header",
            refused(certified, Lacking::WellFormedHeader),
        ),
        ("cleartext", stranger(Stranger::InCleartext)),
    ];
    if asked == Asked::Both {
        clients.push(("no certificate", refused(None, Lacking::Certificate)));
        clients.push((
            "a certificate of another CA",
            stranger(Stranger::OfAnotherCa),
        ));
    }
    clients
}

/// The file after the clean stop is exactly what the writers that were served were answered (SPEC §12.3: "Nothing
/// of a refused call is applied"): their collections and no other, in each the documents of its writer's answered
/// `Put`s and no other, in a commit no older than any answer named. And the writer's lock is free.
fn assert_the_file_holds(path: &Path, load: &Load, context: &str) {
    verify(path, context);
    let found = on_disk(path);
    let expected: Vec<String> = (0..WRITERS).map(|me| format!("w{me}")).collect();
    assert_eq!(
        found.collection_names().unwrap(),
        expected,
        "{context}: the collections in the file"
    );
    for (me, served) in load.wrote.iter().enumerate() {
        let collection = found.collection(&format!("w{me}")).unwrap();
        let held = collection.search_json_text(EVERY_DOCUMENT).unwrap();
        let held: BTreeSet<String> = hit_ids(&held).into_iter().collect();
        let lost: Vec<&String> = served.put.difference(&held).collect();
        let added: Vec<&String> = held.difference(&served.put).collect();
        assert!(
            lost.is_empty() && added.is_empty(),
            "{context}: w{me} lacks {lost:?} of its writer's answered puts, and holds {added:?} beside them"
        );
        assert!(
            found.committed_seq().unwrap() >= served.newest,
            "{context}: writer {me} was answered the commit {}",
            served.newest
        );
    }
    drop(found);
    let db = Db::open(path).unwrap_or_else(|err| panic!("{context}: {err}"));
    db.close().unwrap();
}

/// What the log of a load holds at `level` (SPEC §12.3). At `info`, nothing a peer did: a refused call and a
/// failed handshake are logged at `debug` and no higher, so every line is the server's own, at `INFO`. At `debug`,
/// each cause of a refusal by its kind, and the failed handshakes, each at `DEBUG`: the log is the one the test
/// means.
fn assert_logged_at(level: &str, asked: Asked, log: &str, context: &str) {
    if level == "info" {
        let above: Vec<&str> = log
            .lines()
            .filter(|line| !line.contains(" INFO "))
            .take(5)
            .collect();
        assert!(
            above.is_empty(),
            "{context}: lines above what the server logs for itself: {above:?}"
        );
        return;
    }
    let mut causes = vec![
        "no authorization header",
        "an unknown key",
        "a malformed authorization header",
        "a TLS handshake failed",
    ];
    if asked == Asked::Both {
        causes.push("no client certificate");
    }
    for cause in causes {
        let line = log
            .lines()
            .find(|line| line.contains(cause))
            .unwrap_or_else(|| panic!("{context}: no line for {cause:?} in the log"));
        assert!(line.contains("DEBUG"), "{context}: {line}");
    }
}

/// The same load on a server that asks for nothing, in cleartext, with no client beside it: what [`under_load`]
/// compares its answers with.
fn without_security(runtime: &tokio::runtime::Runtime, stream: u64, context: &str) -> Load {
    let context = format!("{context}: the same load without security");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, &context);
    let reach = Reach {
        addr: server.addr,
        asked: None,
    };
    let done = Arc::new(AtomicBool::new(false));
    let load = served_load(runtime, reach, stream, &done, &context);
    server.stop_cleanly(&context);
    assert_the_file_holds(&path, &load, &context);
    load
}

/// TLS and authentication under load, on the binary (SPEC §12.3, §12.2 "Health", §14; ROADMAP 13.0.11): a server
/// that asks for `asked`, at `--log-level level`, under clients that must be served and clients that must not, all
/// at once and each on a connection of its own.
///
/// Served ([`served_load`]): four writers and two readers with the TEST credentials. Every call of theirs is
/// answered OK with a request id, and what they read at the end is what the same load reads from a server with no
/// security ([`without_security`]). Not served ([`refused_beside`]): every call of a client that lacks a key, a
/// known key, a well-formed header or a certificate is refused `UNAUTHENTICATED` with `PERSIA_UNAUTHENTICATED`
/// and a request id, whatever it asked for; a peer of another CA and a cleartext peer read no status of the
/// service. A prober with no certificate and no key reads 200 from `/livez` and `/readyz` over TLS throughout.
///
/// Then the stop is clean (status 0, no connection cut at the bound), the file is exactly what the writers were
/// answered ([`assert_the_file_holds`]: no refused `Put`, create, `Delete` or drop was applied), and the log holds
/// no key, no digest and no record of the TLS library ([`assert_no_secret_in`], [`assert_logged_at`]).
fn under_load(asked: Asked, level: &str, stream: u64) {
    let context = format!("{asked:?} under load at {level}: seed {}", seed());
    let runtime = clients_runtime();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = secured(&path, asked, &["--log-level", level], &context);
    let reach = Reach {
        addr: server.addr,
        asked: Some(asked),
    };
    let done = Arc::new(AtomicBool::new(false));
    let unserved = refused_beside(&runtime, server.addr, asked, &done, &context);
    let probing = runtime.spawn(probes(server.addr, Arc::clone(&done), context.clone()));
    let load = served_load(&runtime, reach, stream, &done, &context);
    let unserved: Vec<String> = unserved
        .into_iter()
        .map(|(name, client)| {
            let made = joined(&runtime, client, name, &context);
            format!("{name}: {made}")
        })
        .collect();
    let probed = joined(&runtime, probing, "the prober", &context);

    let (exit, log) = server.stop();
    assert_clean_stop(exit, &log, &context);
    assert_no_secret_in(&log, &context);
    assert_logged_at(level, asked, &log, &context);
    assert_the_file_holds(&path, &load, &context);

    let plain = without_security(&runtime, stream, &context);
    assert_eq!(
        load.at_the_end, plain.at_the_end,
        "{context}: what the clients read at the end, and what they read without security"
    );
    println!(
        "security: {context}: {} calls of the valid clients answered, the slowest in {:?} ({}), {} documents put, \
         all in the file and no other; refused or shut out, by client: {unserved:?}; {probed} rounds of both \
         probes answered 200; {} lines of log; without security the slowest call took {:?} ({})",
        load.calls(),
        load.slowest.0,
        load.slowest.1,
        load.documents(),
        log.lines().count(),
        plain.slowest.0,
        plain.slowest.1
    );
}

/// [`under_load`] with client certificates and keys, the log at `debug`: every cause of a refusal is in it, by its
/// kind, and no key.
#[test]
fn keys_and_client_certificates_under_load_serve_the_valid_clients_and_apply_nothing_refused() {
    under_load(Asked::Both, "debug", 0x5EC0_0001);
}

/// [`under_load`] with TLS and keys and no client CA, the log at the default level: nothing a peer did is in it.
#[test]
fn tls_and_keys_under_load_serve_the_valid_clients_and_apply_nothing_refused() {
    under_load(Asked::Keys, "info", 0x5EC0_0002);
}

/// The writers of `in_flight` over TLS, with what the server asks for: their collections, then each on a
/// connection of its own, started on `runtime`.
fn writers_over_tls(
    runtime: &tokio::runtime::Runtime,
    reach: Reach,
    stream: u64,
    answers: &Arc<AtomicUsize>,
    context: &str,
) -> Vec<JoinHandle<Written>> {
    bounded(
        runtime,
        collections_for_the_writers(reach, context),
        context,
    );
    (0..WRITERS)
        .map(|me| {
            let rng = Rng::new(seed(), (stream << 8) | me);
            let answers = Arc::clone(answers);
            runtime.spawn(async move {
                writing(reach.client().await, reach.key(), me, rng, answers).await
            })
        })
        .collect()
}

/// What a restart with the same flags finds (SPEC §8.6, §12.2), over TLS and with the key: the server opens the
/// file, and each writer's collection holds every document of its answered streams, a prefix of the stream its
/// failed call was sending, and nothing else ([`held_to_what_was_told`]). Then it stops cleanly.
fn assert_a_restart_serves_what_was_answered(
    path: &Path,
    asked: Asked,
    written: &[Written],
    context: &str,
) -> String {
    verify(path, context);
    let server = secured(path, asked, &[], context);
    let runtime = support::Runtime::new();
    let channel = tls::channel(&runtime, server.addr, asked.identity())
        .unwrap_or_else(|err| panic!("{context}: the handshake after the restart: {err:?}"));
    let mut client = Client::new(channel);
    let kept = held_to_what_was_told(written, context, |collection| {
        let request = with_key(searching(collection, EVERY_DOCUMENT, 0), TEST_KEY);
        runtime
            .within(LIMIT, client.search(request))
            .map(|found| found.into_inner().response_json)
    });
    drop(client);
    drop(runtime);
    server.stop_cleanly(context);
    kept
}

/// `kill -9` under writes over TLS, on the binary (SPEC §8.6, §12.2, §12.3; ROADMAP 13.0.11): four writers with
/// the TEST key, and the TEST client's certificate in the rounds that ask for one, send `Put` streams and
/// `Commit`s over TLS; SIGKILL comes after a drawn number of answers and a drawn delay. No writer reads a status
/// of the service: each reads its transport's, for a connection that broke. After a restart with the same flags
/// every document of a stream that was answered OK is there; of the stream a writer was sending, a prefix; and
/// nothing else. `persia verify` passes on the file the kill left, where `PERSIA_VERIFY_BIN` names the CLI.
///
/// The rounds alternate client certificates with keys, and keys alone: `PERSIA_SYSTEM_TLS_KILL_ROUNDS`.
#[test]
fn a_kill_under_writes_over_tls_loses_nothing_answered() {
    let seed = seed();
    let rounds = count("PERSIA_SYSTEM_TLS_KILL_ROUNDS", 3);
    let runtime = clients_runtime();
    for round in 0..rounds {
        let asked = Asked::of_round(round);
        let context = format!("a kill under TLS writes ({asked:?}): seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x7151_0000 | round);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let mut server = secured(&path, asked, &[], &context);
        let reach = Reach {
            addr: server.addr,
            asked: Some(asked),
        };
        let answers = Arc::new(AtomicUsize::new(0));
        let stream = 0x7151_C11E_0000 | round;
        let writers = writers_over_tls(&runtime, reach, stream, &answers, &context);
        let target = usize::try_from(10 + rng.below(40)).unwrap();
        wait_for_answers(&answers, target, &server, &context);
        // The drawn moment of the kill, not a wait for anything.
        std::thread::sleep(Duration::from_micros(rng.below(3_000)));
        server.process.kill();
        let log = server.log();

        let written = told(&runtime, writers, &context);
        for (me, written) in written.iter().enumerate() {
            let status = &written.status;
            assert!(
                !answered(status) && error_code(status).is_none(),
                "{context}: the service refused the {} of writer {me}: {status:?}",
                written.last
            );
        }
        assert_no_secret_in(&log, &context);
        let kept = assert_a_restart_serves_what_was_answered(&path, asked, &written, &context);
        let commits: usize = written.iter().map(|written| written.commits).sum();
        println!(
            "security: {context}: killed after {} answers, {commits} commits; {kept}; endings {:?}",
            answers.load(Ordering::SeqCst),
            endings(&written)
        );
    }
}

/// One `Put` stream that never ends by itself, over TLS: the messages its transport took, and its call.
type Sending = (
    Arc<AtomicUsize>,
    JoinHandle<Result<tonic::Response<proto::PutResponse>, Status>>,
);

/// Two clients over TLS that each send an endless `Put` stream into a collection of their own, `c0` and `c1`: one
/// document a message, of 1 MiB and of 3 MiB (the streams of `stop`'s
/// `put_streams_still_sending_at_the_stop_read_the_services_answer`).
fn streams_still_sending(
    runtime: &tokio::runtime::Runtime,
    reach: Reach,
    context: &str,
) -> Vec<Sending> {
    let sizes: [usize; 2] = [1 << 20, 3 << 20];
    let senders = sizes.into_iter().enumerate().map(|(me, size)| {
        let produced = Arc::new(AtomicUsize::new(0));
        let taken = Arc::clone(&produced);
        let context = context.to_owned();
        let call = runtime.spawn(async move {
            let mut client = reach.client().await;
            let collection = format!("c{me}");
            client
                .create_collection(reach.request(texted(&collection)))
                .await
                .unwrap_or_else(|status| panic!("{context}: creating {collection}: {status:?}"));
            let stream = endless_stream(collection, size, taken);
            client.put(reach.request(stream)).await
        });
        (produced, call)
    });
    senders.collect()
}

/// Waits, up to [`LIMIT`], until the transport of every stream has taken two messages: each is sending.
fn wait_until_sending(senders: &[Sending], server: &Server, context: &str) {
    let started = Instant::now();
    while senders
        .iter()
        .any(|(produced, _)| produced.load(Ordering::SeqCst) < 2)
    {
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the streams sent nothing:\n{}",
            server.log()
        );
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// Waits, up to [`LIMIT`], until the server has put the first document of every stream: `Get` finds `d0`, on a
/// connection that is not the stream's (a stream acknowledges no message alone). Each stream's count is then at
/// least one.
async fn first_documents_put(reach: Reach, streams: usize, context: &str) {
    let mut client = reach.client().await;
    for me in 0..streams {
        let collection = format!("c{me}");
        loop {
            // A collection that its stream's client has not created yet is not found: asked again.
            let got = client.get(reach.request(getting(&collection, "d0"))).await;
            match got {
                Ok(got) if got.get_ref().document_json.is_some() => break,
                Ok(_) => {}
                Err(status) if error_code(&status) == Some("PERSIA_NOT_FOUND") => {}
                Err(status) => panic!("{context}: Get of d0 in {collection}: {status:?}"),
            }
            tokio::task::yield_now().await;
        }
    }
}

/// How the streams that were still sending ended (SPEC §12.2 "The stop"): each reads the service's answer,
/// `UNAVAILABLE` as `PERSIA_CLOSED` with its count, which is at least the one document [`first_documents_put`]
/// saw. Returns the counts; a stream that read a status its own transport made is added to `failures`, with
/// nothing of the service's in it.
fn counts_of_the_streams(
    runtime: &tokio::runtime::Runtime,
    senders: Vec<Sending>,
    failures: &mut Vec<String>,
    context: &str,
) -> Vec<(usize, u64)> {
    let mut counts = Vec::new();
    for (me, (_, call)) in senders.into_iter().enumerate() {
        let Err(status) = joined(runtime, call, "a stream that was sending", context) else {
            panic!("{context}: an endless stream was answered with a response");
        };
        if answered(&status) {
            assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
            assert_eq!(
                error_code(&status),
                Some("PERSIA_CLOSED"),
                "{context}: {status:?}"
            );
            let count: u64 = put_count(&status)
                .unwrap_or_else(|| panic!("{context}: no {PUT_COUNT}: {status:?}"))
                .parse()
                .unwrap();
            assert!(
                count >= 1,
                "{context}: stream {me}: its first document was put, and its count is {count}"
            );
            counts.push((me, count));
        } else {
            assert_eq!(error_code(&status), None, "{context}: {status:?}");
            failures.push(format!(
                "{context}: stream {me}: transport {:?} ({})",
                status.code(),
                status.message()
            ));
        }
    }
    counts
}

/// What the writers read of a stop (SPEC §14): a status the service made is `UNAVAILABLE` as `PERSIA_CLOSED`, and
/// a status the writer's transport made carries nothing of the service's. Returns how many read the service's.
fn closed_by_the_stop(written: &[Written], context: &str) -> usize {
    let mut closed = 0;
    for written in written {
        let status = &written.status;
        if answered(status) {
            assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
            assert_eq!(
                error_code(status),
                Some("PERSIA_CLOSED"),
                "{context}: {status:?}"
            );
            closed += 1;
        } else {
            assert_eq!(error_code(status), None, "{context}: {status:?}");
        }
    }
    closed
}

/// The documents a stream's count covers are in the file: the first of the stream, `d0` on.
fn assert_the_counted_documents_are_kept(path: &Path, counts: &[(usize, u64)], context: &str) {
    let db = on_disk(path);
    for (me, count) in counts {
        let collection = db.collection(&format!("c{me}")).unwrap();
        for n in 0..*count {
            assert!(
                collection.get(&format!("d{n}")).unwrap().is_some(),
                "{context}: stream {me}: lost d{n}, which the count {count} covers"
            );
        }
    }
}

/// The bound of the stops of these scenarios: `--shutdown-timeout 20`. Far above what a stop here lasts, so a stop
/// that something held to its bound is told apart from one that nothing held.
const STOP_BOUND: Duration = Duration::from_secs(20);
const STOP_BOUND_FLAG: &str = "20";

/// SIGTERM under TLS with calls in flight, on the binary (SPEC §14, §12.2 "The stop", §12.3: "Everything of §12.2
/// holds over TLS as it does over cleartext: the limits, the request ids, the stop"; ROADMAP 13.0.11).
///
/// In flight at the signal: four writers that send `Put` streams and `Commit`s in a closed loop, and two `Put`
/// streams that are still sending, of 1 MiB and 3 MiB a message, all over TLS with the TEST key, and with the TEST
/// client's certificate in the rounds that ask for one.
///
/// Then: the server exits 0 inside its bound of 20 s, with no connection cut there; each stream that was sending
/// reads the service's answer, `PERSIA_CLOSED` with its count, never its transport's (the server answers, and
/// reads what the client still sends before it closes: over TLS as over cleartext); a writer's last status is
/// `PERSIA_CLOSED` where the service made it; after a restart with the same flags every document of an answered
/// stream is there, of the stream a writer was sending a prefix, and the documents each count covers; and the log
/// holds no key.
///
/// The rounds alternate client certificates with keys, and keys alone: `PERSIA_SYSTEM_TLS_STOP_ROUNDS`.
#[test]
fn a_stop_under_tls_answers_the_calls_in_flight_and_keeps_what_was_answered() {
    let seed = seed();
    let rounds = count("PERSIA_SYSTEM_TLS_STOP_ROUNDS", 2);
    let runtime = clients_runtime();
    let mut failures = Vec::new();
    for round in 0..rounds {
        let asked = Asked::of_round(round);
        let context = format!("a stop under TLS ({asked:?}): seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x7157_0000 | round);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let flags = ["--shutdown-timeout", STOP_BOUND_FLAG];
        let mut server = secured(&path, asked, &flags, &context);
        let reach = Reach {
            addr: server.addr,
            asked: Some(asked),
        };
        let answers = Arc::new(AtomicUsize::new(0));
        let stream = 0x7157_C11E_0000 | round;
        let writers = writers_over_tls(&runtime, reach, stream, &answers, &context);
        let target = usize::try_from(10 + rng.below(30)).unwrap();
        wait_for_answers(&answers, target, &server, &context);
        // The streams start once the writers are in their loops, so what they send before the signal is a few
        // messages, however long the writers took to get there.
        let senders = streams_still_sending(&runtime, reach, &context);
        wait_until_sending(&senders, &server, &context);
        bounded(
            &runtime,
            first_documents_put(reach, senders.len(), &context),
            &context,
        );
        // The drawn moment of the signal, not a wait for anything.
        std::thread::sleep(Duration::from_micros(rng.below(5_000)));

        let before = answers.load(Ordering::SeqCst);
        let signalled = Instant::now();
        server.signal("-TERM");
        let exit = server.exit();
        let took = signalled.elapsed();
        let log = server.log();
        assert_clean_stop(exit, &log, &context);
        assert!(
            took < STOP_BOUND,
            "{context}: the stop took {took:?}, with a bound of {STOP_BOUND:?}: {log}"
        );
        assert_no_secret_in(&log, &context);

        let written = told(&runtime, writers, &context);
        let closed = closed_by_the_stop(&written, &context);
        let counts = counts_of_the_streams(&runtime, senders, &mut failures, &context);
        let kept = assert_a_restart_serves_what_was_answered(&path, asked, &written, &context);
        assert_the_counted_documents_are_kept(&path, &counts, &context);
        println!(
            "security: {context}: exit 0 in {took:?}; {before} answers before the signal, {} in all; {closed} of \
             {WRITERS} writers read PERSIA_CLOSED, endings {:?}; the streams' counts {counts:?}; {kept}",
            answers.load(Ordering::SeqCst),
            endings(&written)
        );
    }
    assert!(
        failures.is_empty(),
        "a stream that was still sending over TLS read its transport's status, not the service's:\n{}",
        failures.join("\n")
    );
}

/// A raw peer in the middle of its TLS handshake: it connects and sends `sent`, the first bytes of a
/// `ClientHello`, or nothing. Its reads wait at most [`LIMIT`].
pub(super) fn in_its_handshake(addr: SocketAddr, sent: &[u8]) -> TcpStream {
    let mut peer = TcpStream::connect(addr).unwrap();
    peer.set_read_timeout(Some(LIMIT)).unwrap();
    peer.write_all(sent).unwrap();
    peer
}

/// Reads a raw peer's connection to its end, which the server must make: how it ended, and how many bytes the
/// server sent before. A connection still open after [`LIMIT`] fails the test.
pub(super) fn read_to_its_end(peer: &mut TcpStream, context: &str) -> (&'static str, usize) {
    let mut sent = Vec::new();
    match peer.read_to_end(&mut sent) {
        Ok(_) => ("the end of its stream", sent.len()),
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => ("a reset", sent.len()),
        Err(err) => panic!("{context}: the peer was not closed: {err}"),
    }
}

/// Whether the server still holds a raw peer's connection and has sent it nothing: a read that would wait.
fn still_open(peer: &TcpStream) -> bool {
    peer.set_nonblocking(true).unwrap();
    let read = peer.peek(&mut [0; 1]);
    peer.set_nonblocking(false).unwrap();
    matches!(read, Err(err) if err.kind() == std::io::ErrorKind::WouldBlock)
}

/// A closed loop of `Stats` on a connection of its own, until `release` or until a call fails: the status that
/// ended it, if one did. A read is served during a stop (SPEC §14), so such loops hold a stop open.
async fn reading_until(
    reach: Reach,
    release: Arc<AtomicBool>,
    answers: Arc<AtomicUsize>,
) -> Option<Status> {
    let mut client = reach.client().await;
    while !release.load(Ordering::SeqCst) {
        let stats = reach.request(proto::StatsRequest {});
        if let Err(status) = client.stats(stats).await {
            return Some(status);
        }
        answers.fetch_add(1, Ordering::SeqCst);
    }
    None
}

/// Waits until the readers were answered `more` times more than now: whether they were. `false` when every reader
/// has ended before that, which ends the wait; a wait past [`LIMIT`] fails the test.
fn answered_again(
    readers: &[JoinHandle<Option<Status>>],
    answers: &AtomicUsize,
    more: usize,
    context: &str,
) -> bool {
    let target = answers.load(Ordering::SeqCst) + more;
    let started = Instant::now();
    while answers.load(Ordering::SeqCst) < target {
        if readers.iter().all(JoinHandle::is_finished) {
            return false;
        }
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the readers neither ended nor were answered"
        );
        std::thread::sleep(Duration::from_micros(200));
    }
    true
}

/// How the readers of a stop ended, once the server has: how many read a status. A reader that a stall of this
/// test let fall silent for the server's 50 ms reads the end of the stop: the service's `PERSIA_CLOSED`, or a
/// status of its own transport.
fn cut_by_the_stop(
    runtime: &tokio::runtime::Runtime,
    readers: Vec<JoinHandle<Option<Status>>>,
    context: &str,
) -> usize {
    let mut cut = 0;
    for reader in readers {
        if let Some(status) = joined(runtime, reader, "a reader", context) {
            if answered(&status) {
                assert_eq!(
                    error_code(&status),
                    Some("PERSIA_CLOSED"),
                    "{context}: {status:?}"
                );
            }
            cut += 1;
        }
    }
    cut
}

/// Waits, up to [`LIMIT`], until the server's log says that it closes its database: the stop's wait for its
/// connections has ended then (SPEC §14), and the final commit has not begun.
fn wait_for_the_close(server: &Server, context: &str) {
    let started = Instant::now();
    while !server.log().contains(CLOSING) {
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the close did not begin: {}",
            server.log()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// How long a peer that the stop must drop may take to read its end, and how long the stop may still wait for its
/// connections once its readers were released: half the 10 seconds after which the server closes a peer that
/// has not spoken by itself (SPEC §12.3), so a peer that the stop dropped is told apart from one that its own
/// bound ended. Each is some milliseconds in a run; neither holds any work of the disk.
const DROPPED_WITHIN: Duration = Duration::from_secs(5);

/// One attempt of [`a_stop_drops_the_handshakes_in_progress_when_it_begins_and_a_peer_that_never_spoke_when_it_ends`]:
/// what it saw when the server still served its readers after it had dropped the two peers that were in their
/// handshakes, and `None` when the readers ended first, which shows nothing.
fn a_stop_held_by_readers(runtime: &tokio::runtime::Runtime, context: &str) -> Option<String> {
    const READERS: usize = 4;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let flags = ["--shutdown-timeout", STOP_BOUND_FLAG];
    let mut server = secured(&path, Asked::Both, &flags, context);
    let reach = Reach {
        addr: server.addr,
        asked: Some(Asked::Both),
    };
    let (release, answers) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicUsize::new(0)),
    );
    let readers: Vec<_> = (0..READERS)
        .map(|_| {
            let (release, answers) = (Arc::clone(&release), Arc::clone(&answers));
            runtime.spawn(reading_until(reach, release, answers))
        })
        .collect();
    wait_for_answers(&answers, 4 * READERS, &server, context);

    // Two peers in their handshakes, then one that finishes its own and sends no request. The server accepts in
    // the order of the connects, so the third's handshake shows that it has accepted all three; and each has its
    // ten seconds from here.
    let hello = Peer::default().hello();
    let mut partial = in_its_handshake(server.addr, hello.split_at(hello.len() / 2).0);
    let mut silent = in_its_handshake(server.addr, &[]);
    let certified = Peer {
        identity: Some(tls::CLIENT),
        ..Peer::default()
    };
    let mut idle =
        bounded(runtime, certified.connect(server.addr), context).unwrap_or_else(|err| {
            panic!("{context}: the handshake of the peer that says nothing: {err}")
        });

    let signalled = Instant::now();
    server.signal("-TERM");
    wait_for_the_signal(&server, context);
    let (partial_ending, _) = read_to_its_end(&mut partial, context);
    let (silent_ending, _) = read_to_its_end(&mut silent, context);
    let dropped = signalled.elapsed();
    // Still serving, after both were dropped: the stop had not ended, and was not about to.
    let held = answered_again(&readers, &answers, 2 * READERS, context);
    let released = Instant::now();
    release.store(true, Ordering::SeqCst);
    wait_for_the_close(&server, context);
    let ended = released.elapsed();
    let exit = server.exit();
    let took = signalled.elapsed();
    let log = server.log();
    assert_eq!(exit.code(), Some(0), "{context}: {log}");
    assert!(
        log.contains("stopped") && !log.contains("panicked"),
        "{context}: {log}"
    );
    assert_no_secret_in(&log, context);
    let read = bounded(runtime, tls::until_closed(&mut idle), context);
    let cut = cut_by_the_stop(runtime, readers, context);
    if !held {
        println!(
            "security: {context}: shows nothing: the readers ended before the peers were read ({cut} by a status)"
        );
        return None;
    }
    assert!(
        dropped < DROPPED_WITHIN,
        "{context}: the peers in their handshakes were closed {dropped:?} after the signal, by another bound \
         than the stop: {log}"
    );
    assert!(
        ended < DROPPED_WITHIN,
        "{context}: the stop waited {ended:?} for its connections after its readers were released: the peer \
         that finished its handshake and sent nothing held it: {log}"
    );
    assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
    assert!(
        took < STOP_BOUND,
        "{context}: the stop took {took:?}, with a bound of {STOP_BOUND:?}: {log}"
    );
    Some(format!(
        "the peer that sent half a ClientHello read {partial_ending} and the silent one {silent_ending}, both \
         within {dropped:?} of the signal, with the readers still served afterwards; once the readers were \
         released the stop closed its database after {ended:?}, the peer that never spoke having read {} bytes \
         and its end; exit 0 {took:?} after the signal ({cut} of {READERS} readers ended by a status)",
        read.len()
    ))
}

/// SPEC §12.3 and §14, on the binary: "A handshake in progress when the stop begins is dropped with its
/// connection". A peer that sent half a `ClientHello` and a peer that connected and sent nothing, under TLS both
/// in their handshakes, are closed when the stop begins: not when it ends, and not at the 10 seconds of a peer
/// that has not spoken. And a peer that finished its handshake and sent no byte of a request, from which the
/// transport has read nothing, is dropped when the transport is told of the stop (§14, §12.2 "Health"). So none
/// of the three holds the stop to `--shutdown-timeout`, here 20 s, nor to its own ten seconds.
///
/// The stop is held open without a timer: four closed loops of `Stats` over TLS, which a stop serves until its
/// bound (§14: "clients that keep calling, reads included, hold it to the bound"). The three peers connect, the
/// signal is sent, and the two in their handshakes are read to their ends, which come within 5 s (some
/// milliseconds in a run; their own bound is 10 s away); then the readers must be answered eight times more, which
/// shows that the server was still in its stop when it had dropped them. Then the readers are released: the
/// server logs that it closes its database within 5 s of that (some 60 ms in a run: the 50 ms without a call,
/// then the shutdown), so the third peer did not hold the wait for the connections, and it exits 0 inside the
/// bound, with no connection cut there.
///
/// A stall of this test's process for the server's 50 ms without a call lets the stop end by itself, and then the
/// peers' ends show nothing: such an attempt is made again, at most five times. A server that drops a handshake
/// at its own ten seconds fails the 5 s here, and one that drops it at the end of its stop never shows the
/// readers served afterwards, and fails after the attempts.
#[test]
fn a_stop_drops_the_handshakes_in_progress_when_it_begins_and_a_peer_that_never_spoke_when_it_ends()
{
    let runtime = clients_runtime();
    for attempt in 0..ATTEMPTS {
        let context = format!("handshakes in progress at a stop, attempt {attempt}");
        if let Some(seen) = a_stop_held_by_readers(&runtime, &context) {
            println!("security: {context}: {seen}");
            return;
        }
    }
    panic!(
        "in {ATTEMPTS} attempts the server never served its readers after it had closed the peers that were in \
         their handshakes: it closes them at the end of its stop, not when the stop begins"
    );
}

/// The bound of a peer that has not spoken (SPEC §12.3: the handshake and the first byte of a request).
const SILENT_BOUND: Duration = Duration::from_secs(10);

/// A server at its limit by connections that nothing replaces (SPEC §12.2 "Load limits" and "Health", §12.3): a
/// prober with no certificate and no key reads 200 from both checks over TLS; a client with the TEST certificate
/// and the TEST key is refused at once, `UNAVAILABLE` with `PERSIA_TRANSIENT`, for the limit on connections; and on
/// the same kind of connection a call with no key is refused for its key, `PERSIA_UNAUTHENTICATED`, when the server
/// is one of `asked`: "before the refusal of a call on a connection of the health checks' reserve".
fn assert_probed_and_refused_at_the_limit(
    runtime: &support::Runtime,
    addr: SocketAddr,
    asked: Option<Asked>,
    context: &str,
) {
    // A connection for each check: an answer over HTTP/1.1 on a connection of the reserve carries
    // `connection: close` (SPEC §12.2 "Load limits").
    for path in ["/livez", "/readyz"] {
        on_the_reserve(|| {
            runtime.block_on(async {
                let mut probe = Peer::default()
                    .connect(addr)
                    .await
                    .unwrap_or_else(|err| panic!("{context}: the probe's handshake: {err}"));
                assert_eq!(tls::get(&mut probe, path).await, 200, "{context}: {path}");
            });
        });
    }
    on_the_reserve(|| {
        let channel = tls::channel(runtime, addr, Some(tls::CLIENT))
            .unwrap_or_else(|err| panic!("{context}: the handshake of a valid client: {err:?}"));
        let mut client = Client::new(channel);
        let stats = with_key(proto::StatsRequest {}, TEST_KEY);
        let refused = runtime.within(LIMIT, client.stats(stats)).unwrap_err();
        assert_refused_for_the_reserve(&refused, context);
        let unkeyed = runtime
            .within(LIMIT, client.stats(proto::StatsRequest {}))
            .unwrap_err();
        if asked.is_some() {
            assert_unauthenticated(&unkeyed, context);
        } else {
            assert_refused_for_the_reserve(&unkeyed, context);
        }
    });
}

/// Eight peers stalled in their handshakes take the whole reserve (SPEC §12.3: "A connection of the health checks'
/// reserve still lives 1 second, handshake included"): a third of them sent half a `ClientHello`, a third all of
/// it but its last byte, a third nothing. The probe behind them waits in the listen queue for the first of them
/// to reach its second, and is answered then; each of the eight is closed by the server, no sooner than a second
/// after `began`; and when the last was, the peers of the limit, `held`, which were accepted before any of them
/// and have ten seconds from `connected` on, are still open. Returns when the probe was answered and when the last of the eight was
/// closed, from `began`.
fn assert_the_reserve_frees_stalled_handshakes(
    runtime: &support::Runtime,
    addr: SocketAddr,
    held: &[&TcpStream],
    connected: Instant,
    context: &str,
) -> (Duration, Duration) {
    let hello = Peer::default().hello();
    let began = Instant::now();
    let mut stalled: Vec<TcpStream> = (0..8)
        .map(|n| {
            let sent = match n % 3 {
                0 => hello.len() / 2,
                1 => hello.len() - 1,
                _ => 0,
            };
            in_its_handshake(addr, hello.split_at(sent).0)
        })
        .collect();
    on_the_reserve(|| {
        runtime.block_on(async {
            let mut probe = Peer::default().connect(addr).await.unwrap_or_else(|err| {
                panic!("{context}: the handshake of the probe behind eight: {err}")
            });
            assert_eq!(tls::get(&mut probe, "/livez").await, 200, "{context}");
        });
    });
    let probed = began.elapsed();
    assert!(
        probed >= RESERVE_LIFETIME,
        "{context}: a probe behind eight stalled handshakes was answered after {probed:?}: the reserve held more \
         than eight"
    );
    for (n, peer) in stalled.iter_mut().enumerate() {
        let _ = read_to_its_end(peer, context);
        let closed = began.elapsed();
        assert!(
            closed >= RESERVE_LIFETIME,
            "{context}: the stalled peer {n} of the reserve was closed after {closed:?}"
        );
    }
    let freed = began.elapsed();
    for (n, peer) in held.iter().enumerate() {
        // A machine that stalled until their own ten seconds had passed shows nothing of these (ROADMAP 13.0.49).
        assert!(
            still_open(peer) || connected.elapsed() >= SILENT_BOUND,
            "{context}: {freed:?} in, the stalled peer {n} of the limit was closed with those of the reserve"
        );
    }
    (probed, freed)
}

/// A new connection with the TEST certificate whose `Stats` with the TEST key is served: one that took a place of
/// the limit. A place comes free when the server has dropped the connection that held it, which no peer sees, so
/// a connection made before that is one of the reserve, is refused for the limit, and the next is tried: until
/// [`LIMIT`], and only that refusal is waited over (as `load`'s `served_on_a_new_connection`).
fn served_on_a_new_connection(
    runtime: &support::Runtime,
    addr: SocketAddr,
    context: &str,
) -> Client {
    let began = Instant::now();
    loop {
        let channel = tls::channel(runtime, addr, Some(tls::CLIENT))
            .unwrap_or_else(|err| panic!("{context}: the handshake of a valid client: {err:?}"));
        let mut client = Client::new(channel);
        let request = with_key(proto::StatsRequest {}, TEST_KEY);
        match runtime.within(LIMIT, client.stats(request)) {
            Ok(_) => return client,
            Err(refused) => assert_refused_for_the_reserve(&refused, context),
        }
        assert!(
            began.elapsed() < LIMIT,
            "{context}: no place of the limit came free"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// When a peer of the limit that never finished was closed, from its connect: at the silent bound, 10 s, and
/// before this test's ceiling of 60 s for a loaded machine.
#[track_caller]
fn assert_closed_at_the_silent_bound(closed: Duration, which: &str, context: &str) {
    assert!(
        closed >= SILENT_BOUND,
        "{context}: {which} was closed after {closed:?}, before the bound"
    );
    assert!(
        closed < SILENT_BOUND * 6,
        "{context}: {which} was closed after {closed:?}"
    );
}

/// Handshakes that never finish, against `--max-connections` and the health checks' reserve, on the binary (SPEC
/// §12.3: "A connection counts against `--max-connections` from its accept, its handshake included, and the 10
/// seconds of §12.2 "Load limits" cover the handshake too: a connection whose peer has not finished the handshake
/// and sent the first byte of a request 10 seconds after the accept is closed. A connection of the health checks'
/// reserve still lives 1 second, handshake included"; §12.2 "Load limits" and "Health").
///
/// A server with `--max-connections 3` and TLS that authenticates nobody: on one that authenticates, a new connection
/// takes the place of such a peer (`a_client_with_a_key_is_served_beside_peers_that_hold_every_connection`). Three
/// peers take its three places and never finish: one connects and sends nothing, one sends half a `ClientHello`,
/// and one finishes its handshake and sends no byte of a request. The third's handshake shows that the server
/// accepted all three: it accepts in the order of the connects. Then:
///
/// 1. At the limit ([`assert_probed_and_refused_at_the_limit`]): the health checks are answered over TLS with no
///    certificate and no key, and a call is refused, `PERSIA_TRANSIENT`: it neither hangs nor waits for a place.
/// 2. The reserve ([`assert_the_reserve_frees_stalled_handshakes`]): eight more stalled handshakes hold it for
///    their second and no longer, and the three of the limit are still open when the last of the eight was closed.
/// 3. The three of the limit are closed by the server at least 10 s after their connects, and then a client is
///    served, a write included.
///
/// The server's log, at the default level, holds nothing of the ten handshakes that never ended, and no key; and
/// the stop is clean.
///
/// This test waits 10 seconds of real time, by design: what it tests are the server's two timers, of 1 s and of
/// 10 s. Each clock starts before its connect and the server's timer at the accept, so a close can never seem
/// early; 60 s is the ceiling for a loaded machine.
#[test]
fn handshakes_that_never_finish_hold_the_limit_for_ten_seconds_and_the_reserve_for_one() {
    let context = "stalled handshakes under --max-connections 3";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = unauthenticated(&path, &["--max-connections", "3"], context);
    let addr = server.addr;
    let runtime = support::Runtime::new();
    let hello = Peer::default().hello();

    let connected = Instant::now();
    let mut silent = in_its_handshake(addr, &[]);
    let mut partial = in_its_handshake(addr, hello.split_at(hello.len() / 2).0);
    let mut idle = runtime
        .block_on(Peer::default().connect(addr))
        .unwrap_or_else(|err| {
            panic!("{context}: the handshake of the peer that then says nothing: {err}")
        });

    assert_probed_and_refused_at_the_limit(&runtime, addr, None, context);
    let refused = connected.elapsed();
    let (probed, freed) = assert_the_reserve_frees_stalled_handshakes(
        &runtime,
        addr,
        &[&silent, &partial],
        connected,
        context,
    );

    // Each of the three is read on a thread of its own, so each time is its own close.
    let (silent_closed, partial_closed, idle_closed) = std::thread::scope(|scope| {
        let silent = scope.spawn(|| (read_to_its_end(&mut silent, context), connected.elapsed()));
        let partial = scope.spawn(|| (read_to_its_end(&mut partial, context), connected.elapsed()));
        let read = runtime.within(LIMIT, tls::until_closed(&mut idle));
        let idle = (read.len(), connected.elapsed());
        (silent.join().unwrap(), partial.join().unwrap(), idle)
    });
    assert_closed_at_the_silent_bound(silent_closed.1, "the peer that sent nothing", context);
    assert_closed_at_the_silent_bound(
        partial_closed.1,
        "the peer that sent half a ClientHello",
        context,
    );
    assert_closed_at_the_silent_bound(idle_closed.1, "the peer that sent no request", context);

    // Their places are free: a client with the certificate and the key is served, and writes.
    let mut client = served_on_a_new_connection(&runtime, addr, context);
    let served_after = connected.elapsed();
    runtime
        .within(
            LIMIT,
            client.create_collection(with_key(named("after"), TEST_KEY)),
        )
        .unwrap_or_else(|status| panic!("{context}: a create after the stalled peers: {status:?}"));
    drop(client);
    drop(runtime);

    let (exit, log) = server.stop();
    assert_clean_stop(exit, &log, context);
    assert_no_secret_in(&log, context);
    assert_logged_at("info", Asked::Both, &log, context);
    assert_eq!(on_disk(&path).collection_names().unwrap(), ["after"]);
    println!(
        "security: {context}: at the limit a valid call was refused within {refused:?} of the first connect; a \
         probe behind eight stalled handshakes of the reserve was answered after {probed:?}, and the last of them \
         closed after {freed:?}; the three of the limit were closed after {:?} ({}, {} bytes), {:?} ({}, {} bytes) \
         and {:?} ({} bytes); a valid client was served after {served_after:?}",
        silent_closed.1,
        silent_closed.0.0,
        silent_closed.0.1,
        partial_closed.1,
        partial_closed.0.0,
        partial_closed.0.1,
        idle_closed.1,
        idle_closed.0
    );
}

/// Eight peers that present nothing to `addr`, of the four kinds that hold a connection: one that sends nothing,
/// one that sends half a `ClientHello`, one that finishes its handshake and sends no request, and one that also
/// asks `/livez`, which it is answered, and keeps its connection. The third and the fourth may lose theirs to the
/// peers after them before they are done: such a peer is one the server ended, which is what the test is about.
fn eight_strangers(runtime: &support::Runtime, addr: SocketAddr) -> Vec<TcpStream> {
    let hello = Peer::default().hello();
    (0..8)
        .map(|n| match n % 4 {
            0 => in_its_handshake(addr, &[]),
            1 => in_its_handshake(addr, hello.split_at(hello.len() / 2).0),
            kind => runtime.block_on(async {
                let mut peer = Peer::default().connect(addr).await.unwrap();
                if kind == 3 {
                    assert_eq!(tls::get(&mut peer, "/livez").await, 200);
                }
                let socket = peer.into_inner().0.into_std().unwrap();
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(LIMIT)).unwrap();
                socket
            }),
        })
        .collect()
}

/// SPEC §12.3 "What authentication bounds" (ROADMAP 13.0.53), on the binary: peers that present no credentials hold
/// no client out. A server with `--max-connections 8` that asks for a key, and one that asks for a certificate too.
///
/// 1. Eight peers with no credentials hold its eight places. A client with what the server asks for connects at
///    once and is served, a write included.
/// 2. Five times eight more such peers come. The client is served after each eight, on the connection it has: one
///    that has authenticated is not replaced. A prober is answered too.
/// 3. Seven more clients connect and are served. All eight places are now theirs, so every peer with no credentials
///    reads the end of its connection.
/// 4. At a limit held by clients the server refuses, as it did: the health checks are answered from the reserve,
///    a call with the key is `PERSIA_TRANSIENT`, one without `PERSIA_UNAUTHENTICATED`; and the eight are served.
///
/// Every peer is on one address here, so the oldest goes first; the choice between addresses is the unit tests' of
/// `src/peers.rs`.
#[test]
fn a_client_with_a_key_is_served_beside_peers_that_hold_every_connection() {
    for asked in [Asked::Both, Asked::Keys] {
        let context = format!("peers without credentials hold --max-connections 8 ({asked:?})");
        let context = context.as_str();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let server = secured(&path, asked, &["--max-connections", "8"], context);
        let addr = server.addr;
        let runtime = support::Runtime::new();
        // A place that does not come free within 100 ms, on a machine that stalls for so long, leaves the client one of
        // the reserve, which is refused and connects again. A server that ended nobody would refuse every attempt.
        let connected = |n: usize| {
            let mut attempt = 0;
            loop {
                attempt += 1;
                let channel =
                    tls::channel(&runtime, addr, asked.identity()).unwrap_or_else(|err| {
                        panic!("{context}: the handshake of client {n}: {err:?}")
                    });
                let mut client = Client::new(channel);
                let answer = client.stats(with_key(proto::StatsRequest {}, TEST_KEY));
                match runtime.within(LIMIT, answer) {
                    Ok(_) => return client,
                    Err(status) => assert_refused_for_the_reserve(&status, context),
                }
                assert!(attempt < ATTEMPTS, "{context}: client {n} was never served");
                println!("security: {context}: client {n} got no place in time, attempt {attempt}");
            }
        };
        let serve = |client: &mut Client, when: &str| {
            let stats = with_key(proto::StatsRequest {}, TEST_KEY);
            runtime
                .within(LIMIT, client.stats(stats))
                .unwrap_or_else(|status| panic!("{context}: {when}: {status:?}"));
        };

        let mut strangers = eight_strangers(&runtime, addr);
        let began = Instant::now();
        let mut client = connected(0);
        let served_after = began.elapsed();
        runtime
            .within(
                LIMIT,
                client.create_collection(with_key(named("notes"), TEST_KEY)),
            )
            .unwrap_or_else(|status| panic!("{context}: a create: {status:?}"));

        for round in 1..=5 {
            strangers.extend(eight_strangers(&runtime, addr));
            serve(&mut client, &format!("after {} peers", 8 + 8 * round));
        }
        runtime.block_on(async {
            let mut probe = Peer::default().connect(addr).await.unwrap();
            assert_eq!(tls::get(&mut probe, "/readyz").await, 200, "{context}");
        });

        let mut clients = vec![client];
        for n in 1..8 {
            clients.push(connected(n));
        }
        let ended = strangers.len();
        for mut stranger in strangers {
            let _ = read_to_its_end(&mut stranger, context);
        }
        assert_probed_and_refused_at_the_limit(&runtime, addr, Some(asked), context);
        for (n, client) in clients.iter_mut().enumerate() {
            serve(client, &format!("client {n} at the end"));
        }
        drop(clients);
        drop(runtime);
        let (exit, log) = server.stop();
        assert_clean_stop(exit, &log, context);
        assert_no_secret_in(&log, context);
        assert_logged_at("info", asked, &log, context);
        println!(
            "security: {context}: a client was served {served_after:?} after its connect, and {ended} peers ended"
        );
    }
}

/// SPEC §12.3 "What authentication bounds" (ROADMAP 13.0.52), on the binary: a peer that fails more than sixteen
/// times in a row on its connection is slowed, and a peer with a valid key beside it is not.
///
/// One raw peer with a wrong key calls `Stats` one call after the other: 16 refusals, then three more, each at
/// least a second after its call. A client with the key, on a connection of its own, has its calls answered all the
/// while: more than ten in each of those three seconds, which a client that waited a second a call could not have.
/// The key on the slowed connection is served while a refusal waits there, before it, and the 16 refusals after it
/// come at once again: with a wait for each they would take sixteen seconds.
///
/// Three seconds of real time and more, by design: the wait is a timer. Each clock starts before its call is sent, so
/// a refusal cannot seem early, and no upper limit is asked of one.
#[test]
fn a_peer_that_keeps_failing_is_slowed_and_one_with_a_key_beside_it_is_not() {
    let context = "a peer that keeps failing";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let keys = key_file(dir.path());
    let flags = ["--api-keys-file", keys.to_str().unwrap()];
    let server = started_with(&path, &flags, context);
    let addr = server.addr;

    let done = Arc::new(AtomicBool::new(false));
    let beside = Arc::clone(&done);
    let keyed_client = std::thread::spawn(move || {
        let runtime = support::Runtime::new();
        let mut client = runtime.client(addr);
        let mut at = Vec::new();
        while !beside.load(Ordering::SeqCst) {
            let stats = with_key(proto::StatsRequest {}, TEST_KEY);
            runtime.within(LIMIT, client.stats(stats)).unwrap();
            at.push(Instant::now());
        }
        at
    });

    let mut peer = peer::Peer::connect(addr, context);
    let message = peer::prefixed(&[]);
    let wrong = format!("Bearer {UNKNOWN_TEST_KEY}");
    let right = format!("Bearer {TEST_KEY}");
    let open = |peer: &mut peer::Peer, bearer: &str| {
        let stream = peer.open_with("Stats", None, &[("authorization", bearer)]);
        peer.send(stream, &message, true);
        stream
    };
    let refused = |peer: &mut peer::Peer, stream: u32| {
        assert_unauthenticated(&peer.answer(stream).status(context), context);
    };
    for _ in 0..REFUSED_AT_ONCE {
        let stream = open(&mut peer, &wrong);
        refused(&mut peer, stream);
    }
    let mut waits = Vec::new();
    for _ in 0..3 {
        let sent = Instant::now();
        let stream = open(&mut peer, &wrong);
        refused(&mut peer, stream);
        let read = Instant::now();
        assert!(
            read - sent >= Duration::from_secs(1),
            "{context}: a refusal after {REFUSED_AT_ONCE} came {:?} after its call",
            read - sent
        );
        waits.push((sent, read));
    }

    // One more that waits; the key beside it on the same connection; and sixteen more that do not wait.
    let sent = Instant::now();
    let waiting = open(&mut peer, &wrong);
    let keyed = open(&mut peer, &right);
    let answer = peer.answer(keyed).status(context);
    assert_eq!(answer.code(), Code::Ok, "{context}: {answer:?}");
    for _ in 0..REFUSED_AT_ONCE {
        let stream = open(&mut peer, &wrong);
        refused(&mut peer, stream);
    }
    let after = sent.elapsed();
    refused(&mut peer, waiting);
    // With a wait for each of the sixteen it would be sixteen seconds.
    assert!(
        after < Duration::from_secs(16),
        "{context}: the refusals after a call with the key took {after:?}"
    );

    done.store(true, Ordering::SeqCst);
    let at = keyed_client.join().unwrap();
    let beside: Vec<usize> = waits
        .iter()
        .map(|(sent, read)| at.iter().filter(|at| (*sent..*read).contains(at)).count())
        .collect();
    println!("security: {context}: calls with the key served in each wait: {beside:?}");
    assert!(
        beside.iter().all(|served| *served > 10),
        "{context}: calls with the key served in each wait: {beside:?}"
    );
    drop(peer);
    server.stop_cleanly(context);
}
