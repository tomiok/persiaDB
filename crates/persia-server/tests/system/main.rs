//! The binary as a system (SPEC §12.2, §14; ROADMAP 13.0.4 to 13.0.8, 13.0.18, 13.0.20): a real `persia-server`
//! process, real connections, and what `cli.rs` and `grpc.rs` leave out.
//!
//! - `crash`: `kill -9` in the middle of answered work (creates, drops, commits, `Put` streams, deletes and
//!   searches), round after round on one file; and the same for blobs, with no `Commit` ever sent.
//! - `soak`: many clients at once, on names they share and names of their own, beside read-only embedded opens.
//! - `stop`, `signals`: SIGTERM under load (`Search` and `PutBlob` among the calls), under peers that never answer
//!   (the bound, ROADMAP 13.0.20) and under an open `Put` stream; more signals during the stop.
//! - `in_flight`: searches running when the stop bound passes, writes in flight at a second signal, and a kill in
//!   the middle of a stop (ROADMAP 13.0.10).
//! - `hostile`: schemas, names, documents, ids, request ids, search requests, cursors, blob references and blobs,
//!   `Put` streams that never end, bytes that are not the protocol, connections that are not HTTP/2.
//! - `files`: a second server on the same file, paths that name no database, a file removed or cut under the
//!   server, a search of a cut file, and a blob of a cut pack.
//! - `moved`: the file, or the blob pack, moved away and back under clients that write, with a clean stop and with
//!   `kill -9` around the moves (ROADMAP 13.0.26, 13.0.33).
//! - `resources`: a write the file system refuses (a create's, a `Put`'s, a `PutBlob`'s), a server out of file
//!   descriptors, and the peak memory of blob calls of the cap, measured.
//! - `limits`: the message limits under the binary's flags (ROADMAP 13.0.12): a raw peer (`peer`) that declares a
//!   length and sends nothing, a kill after a refusal, a restart under another limit, load beside a refusal, the
//!   stop; and the filter nesting bound (ROADMAP 13.0.32) in every shape of chain.
//! - `load`: the limits on load under the binary's flags (ROADMAP 13.0.12, 13.0.24, 13.0.36): connections, a peer
//!   that never speaks, concurrent calls, the request timeout, the streams a connection may make the server reset,
//!   a header list over the transport's limit; and the health checks (ROADMAP 13.0.9, 13.0.19) over HTTP/1.1, of
//!   a poisoned server (in `resources`) and during a stop.
//! - `security`: TLS, API keys and client certificates under the binary's flags (ROADMAP 13.0.11): valid and refused
//!   clients under load, a stop and a kill under TLS writes, and handshakes that never finish against the connection
//!   limit and the reserve.
//! - `strangers`: peers with no credentials that come without a pause, slowed refusals, a stream and a download that
//!   outlive them, a first call that races a replacement, and a stop under all of it (ROADMAP 13.0.52 to 13.0.54).
//! - `again`: `kill -9` while clients put blobs the pack holds, or that another is putting at that moment: the answers
//!   hold, and the pack grows by none of them (ROADMAP 13.0.31).
//! - `unread`, `crowd`: responses nobody reads (ROADMAP 13.0.47): one at a time, then many beside clients that read, on a
//!   connection with an open `Put` stream, and at a stop; and many clients at once that ask for more than the limits
//!   allow, with the memory the server takes for it (ROADMAP 13.0.34, 13.0.35).
//! - `defects`: what the scenarios found and is not fixed yet, as ignored tests with their ROADMAP leaves, and the
//!   tests of the ones fixed since, which run.
//!
//! Every scenario that draws numbers draws them from [`Rng`], seeded by [`seed`]: `PERSIA_SYSTEM_SEED=<n>` replays a
//! run, and the default seed is fixed. The seeded loops name the seed in the failures of their own assertions; a
//! failure inside a helper names the line that called it. A seed fixes what each client asks for and when a kill or a signal
//! is asked for; how the operating system interleaves the processes is not fixed, so every assertion here is an
//! invariant that holds for every interleaving. Every wait has a bound ([`LIMIT`]), and a server that a failing
//! test leaves behind is killed when its [`Process`] is dropped.
//!
//! The loops are short. The `slow` feature makes them longer, and each has a variable for more: the rounds of
//! `PERSIA_SYSTEM_CRASH_ROUNDS` and `PERSIA_SYSTEM_STOP_ROUNDS`, the calls of each client of
//! `PERSIA_SYSTEM_SOAK_STEPS`, the calls of `PERSIA_SYSTEM_NOISE`, and the limits of
//! `PERSIA_SYSTEM_FILE_LIMITS=<first>..<last>` (for the creates) and `PERSIA_SYSTEM_PUT_FILE_LIMITS=<first>..<last>`
//! (for the puts). `PERSIA_VERIFY_BIN=<path of the persia CLI>` runs `persia verify` on the file after every kill,
//! and after the stops of `crash`, `stop` and the refused writes of `resources` ([`verify`]). The three loops that
//! write blobs to disk have a variable only, which the feature leaves alone: the rounds of
//! `PERSIA_SYSTEM_BLOB_CRASH_ROUNDS`, of `PERSIA_SYSTEM_AGAIN_ROUNDS` and of `PERSIA_SYSTEM_BLOB_MEMORY_ROUNDS`.
//! The rounds under TLS have theirs: `PERSIA_SYSTEM_TLS_STOP_ROUNDS` and `PERSIA_SYSTEM_TLS_KILL_ROUNDS`.
//!
//! Linux only: the stop is a signal, the refused write and the missing descriptors are `ulimit`'s, and the peak memory is
//! read from `/proc`. CI runs these scenarios on its Ubuntu job alone: the macOS job compiles this binary to no tests
//! and runs the unit tests, `cli.rs` and `grpc.rs` of this crate, and the Windows job (`test-windows`) runs those three
//! without the tests that need a Unix signal or `/dev/zero`; no other Unix has run the scenarios (ROADMAP 13.0.21).

#![cfg(target_os = "linux")]
#![allow(missing_docs, clippy::unwrap_used, clippy::panic)] // Tests: inputs are fixed.

#[path = "../support/mod.rs"]
mod support;

mod again;
mod crash;
mod crowd;
mod defects;
mod files;
mod hostile;
mod in_flight;
mod limits;
mod load;
mod moved;
mod peer;
mod resources;
mod security;
mod signals;
mod soak;
mod stop;
mod strangers;
mod unread;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use persia::{Db, Document, OpenOptions};
use persia_proto::v1 as proto;
use serde_json::Value;
use tonic::metadata::MetadataMap;
use tonic::transport::Endpoint;
use tonic::{Code, Status};

use support::{Client, Rng, parsed, seed};

/// How long a wait may take. Only a failure takes this long, so it is far above what a loaded machine needs: at 40 s
/// a disk that stalled for seconds a sync failed a test whose stream takes 3 000 of them (ROADMAP 13.0.49).
const LIMIT: Duration = Duration::from_secs(180);

/// How long a stop may take that a test ends by a bound of seconds. A ceiling for a machine under load, not a
/// measurement: the close and its final commit wait for the disk (16 s of one stop, in a run with stalled syncs).
/// The bound itself is held by the warning in the log, which prints it.
const STOP_CEILING: Duration = Duration::from_secs(60);

const REQUEST_ID: &str = "x-request-id";
const ERROR_CODE: &str = "persia-error-code";
const PUT_COUNT: &str = "persia-put-count";

/// What the server's one warning says when the stop bound cut the wait for its connections (SPEC §14). The log's
/// text is no promise of the server's: the tests read it to tell the two ways a stop ends.
const CUT_AT_THE_BOUND: &str = "connections are still open";

/// `default`, or the number in the environment variable `name`: how the long versions of the loops are asked for.
fn count(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |count| count.parse().unwrap())
}

/// The binary, with the flags every scenario gives it.
fn command(db: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_persia-server"));
    command.args(["--db", db.to_str().unwrap(), "--listen", "127.0.0.1:0"]);
    command
}

/// The binary under a file size limit of `blocks` 512-byte blocks, with SIGXFSZ ignored so a write past the limit
/// fails (`EFBIG`) instead of ending the process: a file system that refuses a write, without root. The shell
/// replaces itself with the server, so the process started is the server.
///
/// The limit is the process's, for every file it writes (ROADMAP 13.0.28): under `cargo llvm-cov` that includes the
/// coverage profile an instrumented server writes when it exits, which the limit cuts at `blocks` blocks, and one
/// cut profile fails the whole coverage report ("file header is corrupt", "no profile can be merged"). So this
/// server's profile goes to `/dev/null`, which no size limit applies to, and its coverage is not counted. The
/// variable is set, not removed: without it an instrumented binary writes a `default_*.profraw` in its working
/// directory. A binary that is not instrumented does not read it.
fn command_with_file_limit(db: &Path, blocks: u64) -> Command {
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            "trap '' XFSZ; ulimit -f \"$1\"; shift; exec \"$@\"",
            "sh",
        ])
        .arg(blocks.to_string())
        .arg(env!("CARGO_BIN_EXE_persia-server"))
        .args(["--db", db.to_str().unwrap(), "--listen", "127.0.0.1:0"])
        .env("LLVM_PROFILE_FILE", "/dev/null");
    command
}

/// The binary with at most `descriptors` open files.
fn command_with_descriptor_limit(db: &Path, descriptors: u64) -> Command {
    let mut command = Command::new("sh");
    command
        .args(["-c", "ulimit -n \"$1\"; shift; exec \"$@\"", "sh"])
        .arg(descriptors.to_string())
        .arg(env!("CARGO_BIN_EXE_persia-server"))
        .args(["--db", db.to_str().unwrap(), "--listen", "127.0.0.1:0"]);
    command
}

/// A process of the binary and everything it wrote to standard error. A test that fails leaves no process behind:
/// the drop kills it.
struct Process {
    child: Child,
    log: Arc<Mutex<String>>,
    /// The thread that reads standard error: it ends when the process has, and the log is whole then.
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Process {
    fn drop(&mut self) {
        // Already ended in a passing test; a failure of either call changes nothing.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Process {
    /// Starts `command` and reads its standard error on a thread until the stream ends, so the server never
    /// waits for a reader. The second value receives the address of the "listening on" line, or nothing when
    /// the process ends before it listens.
    fn spawn(mut command: Command) -> (Self, mpsc::Receiver<SocketAddr>) {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let log = Arc::new(Mutex::new(String::new()));
        let (found, listening) = mpsc::channel();
        let written = Arc::clone(&log);
        let reader = std::thread::spawn(move || {
            for line in stderr.lines() {
                let Ok(line) = line else { return };
                if let Some((_, addr)) = line.split_once("listening on ")
                    && let Ok(addr) = addr.trim().parse::<SocketAddr>()
                {
                    // The test may have stopped waiting.
                    let _ = found.send(addr);
                }
                let mut log = written.lock().unwrap();
                log.push_str(&line);
                log.push('\n');
            }
        });
        let process = Self {
            child,
            log,
            reader: Some(reader),
        };
        (process, listening)
    }

    /// What the process wrote to standard error so far; all of it, once [`Process::exit`] has returned.
    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    fn signal(&self, signal: &str) {
        let pid = self.child.id().to_string();
        let sent = Command::new("kill").args([signal, &pid]).status().unwrap();
        assert!(sent.success(), "kill {signal} {pid}");
    }

    /// Waits for the process to end by itself: after [`LIMIT`] it is killed and the test fails. The poll only
    /// bounds a failure; a passing run ends as soon as the process does.
    fn exit(&mut self) -> ExitStatus {
        let started = Instant::now();
        let exit = loop {
            if let Some(exit) = self.child.try_wait().unwrap() {
                break exit;
            }
            if started.elapsed() > LIMIT {
                self.kill();
                panic!("the server did not exit:\n{}", self.log());
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        self.read_to_the_end();
        exit
    }

    /// SIGKILL, at once: nothing of the stop runs.
    fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.read_to_the_end();
    }

    /// The process has ended, so its standard error has too: waits for the thread that reads it.
    fn read_to_the_end(&mut self) {
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
    }
}

/// A server that listens.
struct Server {
    process: Process,
    addr: SocketAddr,
}

impl Server {
    /// A server started by `command` that listens, or the exit status and the log of one that ended before it
    /// listened.
    fn launch(command: Command) -> Result<Self, (ExitStatus, String)> {
        let (mut process, listening) = Process::spawn(command);
        match listening.recv_timeout(LIMIT) {
            Ok(addr) => Ok(Self { process, addr }),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let exit = process.exit();
                Err((exit, process.log()))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                process.kill();
                panic!(
                    "the server did not say where it listens:\n{}",
                    process.log()
                );
            }
        }
    }

    /// A server over `db`, which must open: a database that a kill left behind opens again (never exit status 3).
    fn start(db: &Path, context: &str) -> Self {
        Self::launch(command(db)).unwrap_or_else(|(exit, log)| {
            panic!("{context}: the server ended ({exit}) before it listened:\n{log}")
        })
    }

    fn log(&self) -> String {
        self.process.log()
    }

    fn is_running(&mut self) -> bool {
        self.process.child.try_wait().unwrap().is_none()
    }

    fn signal(&self, signal: &str) {
        self.process.signal(signal);
    }

    /// Waits, with a bound, for the process to end by itself.
    fn exit(&mut self) -> ExitStatus {
        self.process.exit()
    }

    /// SIGKILL, at once: nothing of the stop runs.
    fn kill(mut self) {
        self.process.kill();
    }

    /// SIGTERM, and the exit status and the log of the stop. A connection still open then is cut at the bound
    /// (SPEC §14), which `stop_cleanly` reports as a failure.
    fn stop(mut self) -> (ExitStatus, String) {
        self.signal("-TERM");
        let exit = self.exit();
        (exit, self.log())
    }

    /// The clean stop of SPEC §14: status 0, no panic on the way, and every connection ended before the bound. A
    /// scenario that leaves one open fails here, after the bound's 5 seconds, instead of passing 5 seconds late.
    fn stop_cleanly(self, context: &str) {
        let (exit, log) = self.stop();
        assert_eq!(exit.code(), Some(0), "{context}: {log}");
        assert!(log.contains("stopped"), "{context}: {log}");
        assert!(!log.contains("panicked"), "{context}: {log}");
        assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
    }
}

fn clients_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
}

async fn connect(addr: SocketAddr) -> Result<Client, tonic::transport::Error> {
    let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
    Ok(Client::new(endpoint.connect().await?))
}

fn named(name: &str) -> proto::CreateCollectionRequest {
    proto::CreateCollectionRequest {
        schema_json: format!(r#"{{"name": "{name}", "fields": {{}}}}"#),
    }
}

fn dropping(name: &str) -> proto::DropCollectionRequest {
    proto::DropCollectionRequest {
        name: name.to_owned(),
    }
}

fn listing(min_seq: u64) -> proto::ListCollectionsRequest {
    proto::ListCollectionsRequest { min_seq }
}

/// Where a document is: its collection, then its id.
type Place = (String, String);

/// The create of a collection `name` whose documents hold one stored number, `v`: a scenario that puts one id more
/// than once tells the versions apart by it.
fn versioned(name: &str) -> proto::CreateCollectionRequest {
    proto::CreateCollectionRequest {
        schema_json: format!(
            r#"{{"name": "{name}", "fields": {{"v": {{"type": "i64", "stored": true}}}}}}"#
        ),
    }
}

/// The text of the document `id` of a [`versioned`] collection at the version `v`. One text both ways: what a `Put`
/// sends, and what `Get` returns for it (SPEC §6.4.1 "Output": the id, then the fields).
fn at_version(id: &str, v: u64) -> String {
    format!(r#"{{"id":"{id}","v":{v}}}"#)
}

/// The text of a document with this id and no fields, which is also the text `Get` returns for it.
fn bare(id: &str) -> String {
    format!(r#"{{"id":"{id}"}}"#)
}

/// One message of a `Put` stream: these documents' texts, for `collection`.
fn putting(collection: &str, documents_json: Vec<String>) -> proto::PutRequest {
    proto::PutRequest {
        collection: collection.to_owned(),
        documents_json,
    }
}

fn deleting(collection: &str, id: &str) -> proto::DeleteRequest {
    proto::DeleteRequest {
        collection: collection.to_owned(),
        id: id.to_owned(),
    }
}

/// A `Get` that asks for no commit (`min_seq` 0): the node's newest state.
fn getting(collection: &str, id: &str) -> proto::GetRequest {
    proto::GetRequest {
        collection: collection.to_owned(),
        id: id.to_owned(),
        min_seq: 0,
    }
}

/// `Put` of a stream of `messages` that then ends: the response's `manifest_seq`.
fn put(
    runtime: &support::Runtime,
    client: &mut Client,
    messages: Vec<proto::PutRequest>,
) -> Result<u64, Status> {
    runtime
        .within(LIMIT, client.put(support::sent(messages)))
        .map(|put| put.into_inner().manifest_seq)
}

/// The text `Get` returns for the document `id` of `collection`; nothing for an id that has no document.
fn get(
    runtime: &support::Runtime,
    client: &mut Client,
    collection: &str,
    id: &str,
) -> Result<Option<String>, Status> {
    runtime
        .within(LIMIT, client.get(getting(collection, id)))
        .map(|got| got.into_inner().document_json)
}

/// Waits until `Get` finds the document `id` of `collection`, on a connection that is not its stream's. A `Put`
/// stream acknowledges no message alone, so this is how a scenario knows that the server put a message of a stream
/// that is still open. A wait past [`LIMIT`] fails the test.
fn wait_for_the_document(
    runtime: &support::Runtime,
    client: &mut Client,
    collection: &str,
    id: &str,
    context: &str,
) {
    let started = Instant::now();
    loop {
        let found = get(runtime, client, collection, id)
            .unwrap_or_else(|status| panic!("{context}: Get of {id:?}: {status:?}"));
        if found.is_some() {
            return;
        }
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the server never put the document {id:?}"
        );
    }
}

/// The request JSON (SPEC §7.1.4) of a search for every document of a collection: `q` left out matches every
/// document, `relax: false` runs the plain search, which has no time budget to truncate a page on a loaded machine
/// (§7.6), and 10 000 is the largest page (§7.4). No scenario here holds more documents in one collection.
const EVERY_DOCUMENT: &str = r#"{"relax": false, "limit": 10000}"#;

/// A `Search` of `collection` with the request `request_json`, from a commit at least `min_seq`.
fn searching(collection: &str, request_json: &str, min_seq: u64) -> proto::SearchRequest {
    proto::SearchRequest {
        collection: collection.to_owned(),
        request_json: request_json.to_owned(),
        min_seq,
    }
}

/// The response JSON of a `Search` that asks for no commit (`min_seq` 0): the node's newest state.
fn search(
    runtime: &support::Runtime,
    client: &mut Client,
    collection: &str,
    request_json: &str,
) -> Result<String, Status> {
    let request = searching(collection, request_json, 0);
    runtime
        .within(LIMIT, client.search(request))
        .map(|found| found.into_inner().response_json)
}

/// The documents of a search response's hits, in their order (SPEC §7.5.2): each hit's `document`.
#[track_caller]
fn hit_documents(response_json: &str) -> Vec<Value> {
    let response = parsed(response_json);
    let hits = response.get("hits").unwrap().as_array().unwrap();
    hits.iter()
        .map(|hit| hit.get("document").unwrap().clone())
        .collect()
}

/// The ids of a search response's hits, sorted: what a search found, whatever its ranking.
#[track_caller]
fn hit_ids(response_json: &str) -> Vec<String> {
    let mut ids: Vec<String> = hit_documents(response_json)
        .iter()
        .map(|document| document.get("id").unwrap().as_str().unwrap().to_owned())
        .collect();
    ids.sort_unstable();
    ids
}

/// The `manifest_seq` of a `Stats`: the call every scenario asks a server that must still be serving.
fn stats(runtime: &support::Runtime, client: &mut Client) -> Result<u64, Status> {
    runtime
        .within(LIMIT, client.stats(proto::StatsRequest {}))
        .map(|stats| stats.into_inner().manifest_seq)
}

/// `len` bytes drawn from `rng`: two draws give two blobs, and no chunk of one repeats another.
fn drawn_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    let mut drawn = Vec::with_capacity(len + 8);
    while drawn.len() < len {
        drawn.extend(rng.next().to_le_bytes());
    }
    drawn.truncate(len);
    drawn
}

/// A `PutBlobRequest` of `data` with nothing else set: the embedded default `mime`, no annotation, no expected id.
fn blob_of(data: Vec<u8>) -> proto::PutBlobRequest {
    proto::PutBlobRequest {
        data,
        ..proto::PutBlobRequest::default()
    }
}

/// A `GetBlob` of `reference` that asks for no commit (`min_seq` 0).
fn getting_blob(reference: &proto::BlobRef) -> proto::GetBlobRequest {
    proto::GetBlobRequest {
        blob_ref: Some(reference.clone()),
        min_seq: 0,
    }
}

/// `client` with its receive limit raised to read a blob of the cap: tonic's default is 4 MiB, under the 16 MiB a
/// `GetBlobResponse` may hold (SPEC §12.2 "Message sizes").
fn reading_blobs(client: Client) -> Client {
    client.max_decoding_message_size(usize::MAX)
}

fn put_blob(
    runtime: &support::Runtime,
    client: &mut Client,
    request: proto::PutBlobRequest,
) -> Result<proto::PutBlobResponse, Status> {
    runtime
        .within(LIMIT, client.put_blob(request))
        .map(tonic::Response::into_inner)
}

/// The bytes `GetBlob` returns for `reference`, through a client of [`reading_blobs`].
fn get_blob(
    runtime: &support::Runtime,
    client: &mut Client,
    reference: &proto::BlobRef,
) -> Result<Vec<u8>, Status> {
    runtime
        .within(LIMIT, client.get_blob(getting_blob(reference)))
        .map(|got| got.into_inner().data)
}

/// The reference of an answered `PutBlob` of `data` (SPEC §12.2): always present, with the data's length and an id
/// of 64 lowercase hex digits.
#[track_caller]
fn stored_reference(answer: proto::PutBlobResponse, data: &[u8], context: &str) -> proto::BlobRef {
    let reference = answer
        .blob_ref
        .unwrap_or_else(|| panic!("{context}: a PutBlob answer without a reference"));
    assert_eq!(
        reference.size,
        data.len() as u64,
        "{context}: the size of {reference:?}"
    );
    let is_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    assert!(
        reference.blob_id.len() == 64 && reference.blob_id.bytes().all(is_hex),
        "{context}: the id of {reference:?}"
    );
    reference
}

/// The embedded reference that a reference of the protocol writes: for a read of the file through the embedded API.
#[track_caller]
fn as_embedded(reference: &proto::BlobRef) -> persia::BlobRef {
    let user_meta: BTreeMap<String, String> = reference
        .user_meta
        .iter()
        .map(|entry| (entry.key.clone(), entry.value.clone()))
        .collect();
    persia::blob_ref(
        reference.blob_id.parse().unwrap(),
        reference.size,
        reference.mime.clone(),
        reference.chunk_size,
        user_meta,
    )
    .unwrap()
}

/// An embedded reference as the protocol writes it: the id's text, and the annotations in the byte order of their
/// keys, which is the map's.
fn as_proto(reference: &persia::BlobRef) -> proto::BlobRef {
    let entry = |(key, value): (&String, &String)| proto::MetaEntry {
        key: key.clone(),
        value: value.clone(),
    };
    proto::BlobRef {
        blob_id: reference.blob_id().to_string(),
        size: reference.size(),
        mime: reference.mime().to_owned(),
        chunk_size: reference.chunk_size(),
        user_meta: reference.user_meta().iter().map(entry).collect(),
    }
}

/// The blob `reference` names, whole, as the embedded API reads it from an open database.
#[track_caller]
fn blob_in(db: &Db, reference: &proto::BlobRef) -> persia::Result<Vec<u8>> {
    db.get_blob_range(&as_embedded(reference), 0..reference.size)
}

/// The pack file of the database at `db`, `<db>.blobs` (SPEC §9.3).
fn pack_of(db: &Path) -> std::path::PathBuf {
    let mut pack = db.as_os_str().to_owned();
    pack.push(".blobs");
    pack.into()
}

/// The one `x-request-id` of a response, if it has any. Two of them is a failure of the server.
fn request_id(metadata: &MetadataMap) -> Option<String> {
    let mut ids = metadata.get_all(REQUEST_ID).iter();
    let id = ids.next()?.to_str().unwrap().to_owned();
    assert!(ids.next().is_none(), "two request ids: {metadata:?}");
    Some(id)
}

fn error_code(status: &Status) -> Option<&str> {
    status
        .metadata()
        .get(ERROR_CODE)
        .map(|code| code.to_str().unwrap())
}

/// The `persia-put-count` of a `Put` status (SPEC §12.2): absent means the count is unknown, never zero.
fn put_count(status: &Status) -> Option<&str> {
    status
        .metadata()
        .get(PUT_COUNT)
        .map(|count| count.to_str().unwrap())
}

/// Whether the service answered with this status: it came off the wire (a status the client's transport made, for
/// a connection that broke or a refused stream, has the error as its source) and carries a request id. The id
/// alone does not say it: a response cut after its head gives the transport's status the head's metadata.
fn answered(status: &Status) -> bool {
    status.metadata().contains_key(REQUEST_ID) && std::error::Error::source(status).is_none()
}

fn is_generated(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// How a `Put` stream that was open when the stop began ended (SPEC §12.2 "The stop"), for a stream that was not
/// sending then. The service answers it `UNAVAILABLE` as `PERSIA_CLOSED`, with `count`, the documents of every
/// message it put, and an id the server made; a status the transport made in its place carries nothing of the
/// service's. Returns which of the two it was, for the test's report: no test asserts that it is the first.
fn assert_ended_by_the_stop(status: &Status, count: &str, context: &str) -> &'static str {
    if answered(status) {
        assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
        assert_eq!(
            error_code(status),
            Some("PERSIA_CLOSED"),
            "{context}: {status:?}"
        );
        assert_eq!(put_count(status), Some(count), "{context}: {status:?}");
        let id = request_id(status.metadata()).unwrap();
        assert!(is_generated(&id), "{context}: {status:?}");
        "PERSIA_CLOSED"
    } else {
        assert_eq!(error_code(status), None, "{context}: {status:?}");
        "a transport error"
    }
}

/// Byte order, each name once (SPEC §12.2: `Db::collection_names`).
fn assert_sorted_and_unique(names: &[String], context: &str) {
    assert!(
        names
            .windows(2)
            .all(|pair| matches!(pair, [a, b] if a.as_bytes() < b.as_bytes())),
        "{context}: not in byte order, or a name twice: {names:?}"
    );
}

/// What a read-only open of the file finds: the newest commit on disk. It takes no writer lock and writes nothing to
/// the container; it holds a reader lease in `<name>.persia.blobs.leases/` (SPEC §9.3).
fn on_disk(path: &Path) -> Db {
    OpenOptions::new().read_only(true).open(path).unwrap()
}

/// `persia verify` on the file, when `PERSIA_VERIFY_BIN` names the CLI: every check of an open, every segment's
/// bytes, and the bytes after the last commit. It takes no writer lock, so it runs beside a live writer too. The
/// CLI belongs to another crate, so cargo does not build it for this test: without the variable nothing runs.
fn verify(path: &Path, context: &str) {
    let Ok(cli) = std::env::var("PERSIA_VERIFY_BIN") else {
        return;
    };
    let out = Command::new(cli).arg("verify").arg(path).output().unwrap();
    assert!(
        out.status.success(),
        "{context}: persia verify: {}\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
