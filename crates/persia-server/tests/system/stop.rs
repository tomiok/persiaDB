//! SIGTERM under load (SPEC §14): clients call in a loop when the signal comes. The server ends the calls in
//! flight, refuses the rest, closes the database and exits 0; what it answered is in the file.
//!
//! And SIGTERM under peers that never end (ROADMAP 13.0.20): the stop waits for them up to its bound, then closes
//! the database without them.

use std::io::{Read as _, Write as _};

use super::*;

/// How a client's loop ended.
#[derive(Debug)]
struct Ended {
    /// The names whose create was answered.
    created: Vec<String>,
    /// The create that was refused or lost, if the last call was one.
    in_doubt: Option<String>,
    newest: u64,
    /// The status of the last call.
    status: Status,
}

/// One client: a create, a commit, a listing, and again, until a call fails. The connection is closed then, with
/// the client: the stop waits for it.
async fn client(addr: SocketAddr, me: u64, answers: Arc<AtomicUsize>) -> Ended {
    let mut client = connect(addr).await.unwrap();
    let mut created = Vec::new();
    let mut newest = 0;
    let mut n = 0_u64;
    loop {
        let name = format!("c{me}n{n}");
        let is_create = n.is_multiple_of(3);
        let answer = match n % 3 {
            0 => client
                .create_collection(named(&name))
                .await
                .map(|created| created.into_inner().manifest_seq),
            1 => client
                .commit(proto::CommitRequest {})
                .await
                .map(|committed| committed.into_inner().manifest_seq),
            _ => client
                .list_collections(listing(newest))
                .await
                .map(|listed| listed.into_inner().manifest_seq),
        };
        let seq = match answer {
            Ok(seq) => seq,
            Err(status) => {
                return Ended {
                    created,
                    in_doubt: is_create.then_some(name),
                    newest,
                    status,
                };
            }
        };
        assert!(
            seq >= newest,
            "client {me}: manifest_seq went back from {newest} to {seq}"
        );
        newest = seq;
        if is_create {
            created.push(name);
        }
        answers.fetch_add(1, Ordering::SeqCst);
        n += 1;
    }
}

/// What the clients of one round were told, together.
#[derive(Debug, Default)]
struct Told {
    acknowledged: BTreeSet<String>,
    in_doubt: BTreeSet<String>,
    newest: u64,
    /// How each client's last call ended, for the report.
    endings: Vec<String>,
}

impl Told {
    /// Adds one client's ending. The service refuses a call during a stop only because it is stopping
    /// (`UNAVAILABLE` as `PERSIA_CLOSED`: a write that reached it once the stop began, any call once the database
    /// is closing; SPEC §14); any other failure of its own fails the test. A failure the transport made carries
    /// nothing of the server's (SPEC §12.2 "Errors").
    fn add(&mut self, ended: Ended, context: &str) {
        let status = &ended.status;
        if answered(status) {
            assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
            assert_eq!(
                error_code(status),
                Some("PERSIA_CLOSED"),
                "{context}: {status:?}"
            );
            self.endings.push("PERSIA_CLOSED".to_owned());
        } else {
            assert_eq!(error_code(status), None, "{context}: {status:?}");
            let ending = format!("transport {:?} ({})", status.code(), status.message());
            self.endings.push(ending);
        }
        self.acknowledged.extend(ended.created);
        self.in_doubt.extend(ended.in_doubt);
        self.newest = self.newest.max(ended.newest);
    }

    /// The file after the exit: the lock is released, and the final commit holds every answered create and
    /// nothing nobody asked for. Returns how many creates that were not answered are there all the same.
    fn assert_kept(&self, path: &Path, context: &str) -> usize {
        verify(path, context);
        let db = Db::open(path).unwrap_or_else(|err| panic!("{context}: {err}"));
        let names: BTreeSet<String> = db.collection_names().unwrap().into_iter().collect();
        assert!(db.committed_seq().unwrap() >= self.newest, "{context}");
        db.close().unwrap();
        for name in &self.acknowledged {
            assert!(
                names.contains(name),
                "{context}: lost {name:?}, whose create was answered"
            );
        }
        for name in names.difference(&self.acknowledged) {
            assert!(
                self.in_doubt.contains(name),
                "{context}: a collection nobody created: {name:?}"
            );
        }
        names.difference(&self.acknowledged).count()
    }
}

#[test]
fn sigterm_under_load_exits_zero_and_keeps_what_was_answered() {
    let default = if cfg!(feature = "slow") { 60 } else { 3 };
    let rounds = count("PERSIA_SYSTEM_STOP_ROUNDS", default);
    let seed = seed();
    let runtime = clients_runtime();
    for round in 0..rounds {
        let context = format!("seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x570F_0000 | round);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let mut server = Server::start(&path, &context);
        let answers = Arc::new(AtomicUsize::new(0));
        let clients: Vec<_> = (0..4_u64)
            .map(|me| runtime.spawn(client(server.addr, me, Arc::clone(&answers))))
            .collect();

        // The signal: after a drawn number of answers and a drawn delay, with calls in flight.
        let target = usize::try_from(10 + rng.below(40)).unwrap();
        let started = Instant::now();
        while answers.load(Ordering::SeqCst) < target {
            assert!(
                started.elapsed() < LIMIT,
                "{context}: the clients got no answers"
            );
            std::thread::sleep(Duration::from_micros(200));
        }
        std::thread::sleep(Duration::from_micros(rng.below(2_000)));
        let signalled = Instant::now();
        server.signal("-TERM");
        let exit = server.exit();
        let took = signalled.elapsed();
        let log = server.log();
        assert_eq!(exit.code(), Some(0), "{context}: {log}");
        assert!(
            log.contains("SIGTERM") && log.contains("stopped"),
            "{context}: {log}"
        );
        assert!(!log.contains("panicked"), "{context}: {log}");
        // Each client closes its connection at its first failed call, so the stop lasts as long as the calls in
        // flight. One that needed its bound for them would exit 0 as well: the bound is for peers that never end.
        assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");

        let mut told = Told::default();
        for client in clients {
            let ended = runtime
                .block_on(async { tokio::time::timeout(LIMIT, client).await })
                .unwrap_or_else(|_| panic!("{context}: a client did not see the stop"))
                .unwrap_or_else(|panic| panic!("{context}: a client failed: {panic}"));
            told.add(ended, &context);
        }
        let applied = told.assert_kept(&path, &context);
        println!(
            "stop: {context}: exit 0 in {took:?} after {} answers, {} creates answered, {} in doubt \
             ({applied} applied), endings {:?}",
            answers.load(Ordering::SeqCst),
            told.acknowledged.len(),
            told.in_doubt.len(),
            told.endings,
        );
    }
}

/// HTTP/2's client preface (RFC 9113 §3.4), and the frame types and the flag the raw peers use (§6).
const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const HEADERS: u8 = 1;
const RST_STREAM: u8 = 3;
const SETTINGS: u8 = 4;
const PING: u8 = 6;
const GOAWAY: u8 = 7;
/// `ACK` on SETTINGS and PING.
const ACK: u8 = 0x1;
/// `END_HEADERS` on HEADERS, without `END_STREAM`: the request's body is still to come.
const END_HEADERS: u8 = 0x4;

/// One HTTP/2 frame: its 9-byte header (length, type, flags, stream), then the payload.
fn frame(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let [_, high, middle, low] = u32::try_from(payload.len()).unwrap().to_be_bytes();
    let mut bytes = vec![high, middle, low, kind, flags];
    bytes.extend_from_slice(&stream.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// The HEADERS frame that starts the gRPC call `method` on `stream` and does not end it. The header block is
/// HPACK (RFC 7541) by hand, with no Huffman coding and nothing added to the dynamic table: `:method POST` and
/// `:scheme http` from the static table, then `:path`, `:authority`, `content-type` and `te` as literals.
fn headers(stream: u32, method: &str) -> Vec<u8> {
    let path = format!("/persia.v1.PersiaService/{method}");
    let mut block = vec![0x83, 0x86];
    block.extend_from_slice(&[0x04, u8::try_from(path.len()).unwrap()]);
    block.extend_from_slice(path.as_bytes());
    block.extend_from_slice(&[0x01, 9]);
    block.extend_from_slice(b"localhost");
    block.extend_from_slice(&[0x0f, 0x10, 16]);
    block.extend_from_slice(b"application/grpc");
    block.extend_from_slice(&[0x00, 2]);
    block.extend_from_slice(b"te");
    block.push(8);
    block.extend_from_slice(b"trailers");
    frame(HEADERS, END_HEADERS, stream, &block)
}

/// The type, the flags and the payload of the next frame the server sent.
fn read_frame(peer: &mut std::net::TcpStream) -> std::io::Result<(u8, u8, Vec<u8>)> {
    let mut head = [0_u8; 9];
    peer.read_exact(&mut head)?;
    let [high, middle, low, kind, flags, ..] = head;
    let length = usize::from(high) << 16 | usize::from(middle) << 8 | usize::from(low);
    let mut payload = vec![0; length];
    peer.read_exact(&mut payload)?;
    Ok((kind, flags, payload))
}

/// A raw connection that the server has accepted: the transport sends its settings frame before it reads anything,
/// so a peer that sent nothing can read it. A connection still in the listen backlog would be reset by the stop
/// and hold nothing. The frame is read whole, so what the peer reads next starts at a frame.
fn accepted(addr: SocketAddr, context: &str) -> std::net::TcpStream {
    let mut peer = std::net::TcpStream::connect(addr).unwrap();
    peer.set_read_timeout(Some(LIMIT)).unwrap();
    let (kind, flags, _) = read_frame(&mut peer).unwrap_or_else(|err| panic!("{context}: {err}"));
    assert_eq!((kind, flags & ACK), (SETTINGS, 0), "{context}");
    peer
}

/// Reads what is left of a peer's connection, which must have ended: the end of the stream, or a reset (the
/// server's process closed a socket that still held bytes it had not read). A connection still open fails the
/// test at the read's limit. Returns how it ended and the types of the frames the server sent before that: every
/// peer has read whole frames so far, so the rest is read frame by frame, and a frame that the end cut is the end.
fn read_to_the_end(peer: &mut std::net::TcpStream, context: &str) -> (&'static str, Vec<u8>) {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    let mut kinds = Vec::new();
    loop {
        match read_frame(peer) {
            Ok((kind, _, _)) => kinds.push(kind),
            Err(err) if err.kind() == UnexpectedEof => return ("the end of its stream", kinds),
            Err(err) if matches!(err.kind(), ConnectionReset | ConnectionAborted | BrokenPipe) => {
                return ("a reset", kinds);
            }
            Err(err) => panic!("{context}: the connection did not end: {err}"),
        }
    }
}

/// Whether the server answered or refused a stream: its HEADERS, also those of a status with no body, or its
/// `RST_STREAM`. Neither comes for a call that is accepted and whose request has not ended.
fn ends_a_call(kind: u8) -> bool {
    kind == HEADERS || kind == RST_STREAM
}

/// The next frame of a peer with one open call, during the stop: a frame that ends the call fails the test.
fn next_frame(peer: &mut std::net::TcpStream, awaited: &str, context: &str) -> (u8, u8, Vec<u8>) {
    let (kind, flags, payload) = read_frame(peer)
        .unwrap_or_else(|err| panic!("{context}: no {awaited} from the stop: {err}"));
    assert!(
        !ends_a_call(kind),
        "{context}: a frame of type {kind} ended the call before the {awaited}"
    );
    (kind, flags, payload)
}

/// The shutdown as a peer with one open call answers it: reads up to the stop's PING, acknowledges it, and reads
/// up to the GOAWAY that follows the acknowledgement. Returns the last stream which that GOAWAY says the server
/// took.
fn acknowledge_the_shutdown(peer: &mut std::net::TcpStream, context: &str) -> u32 {
    loop {
        let (kind, flags, payload) = next_frame(peer, "PING", context);
        if kind == PING && flags & ACK == 0 {
            let acknowledged = frame(PING, ACK, 0, &payload);
            peer.write_all(&acknowledged).unwrap();
            break;
        }
    }
    loop {
        let (kind, _, payload) = next_frame(peer, "GOAWAY after the acknowledgement", context);
        if kind == GOAWAY {
            // The payload starts with the last stream id, under a reserved bit (RFC 9113 §6.8).
            let id = payload.first_chunk::<4>().copied();
            let id = id.unwrap_or_else(|| panic!("{context}: a GOAWAY of {payload:?}"));
            return u32::from_be_bytes(id) & 0x7fff_ffff;
        }
    }
}

/// Creates the collection `kept` and puts the document `left` into it with no `Commit` after it: the seq the create
/// answered, and the seq the `Put` answered.
fn a_collection_and_a_put_that_no_call_commits(server: &Server, context: &str) -> (u64, u64) {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let created = runtime
        .within(LIMIT, client.create_collection(named("kept")))
        .unwrap_or_else(|status| panic!("{context}: {status}"))
        .into_inner()
        .manifest_seq;
    // A document that no call commits: `Put` answers once it is durable in the WAL, and names the newest commit,
    // which does not hold it.
    let left = proto::PutRequest {
        collection: "kept".to_owned(),
        documents_json: vec![r#"{"id": "left"}"#.to_owned()],
    };
    let put = runtime
        .within(LIMIT, client.put(support::sent(vec![left])))
        .unwrap_or_else(|status| panic!("{context}: {status}"))
        .into_inner()
        .manifest_seq;
    (created, put)
}

/// ROADMAP 13.0.20's [T], on the binary and its real bound (SPEC §14): peers that never end hold the stop for the
/// bound's 5 seconds and no longer. Then the server closes the database without them and exits 0, with one
/// warning in its log, and their connections end with the process.
///
/// The four peers are the ways a connection stays open that no client library would produce, so they are raw
/// sockets: one that sent nothing; one that sent only the HTTP/2 preface; one that completed the handshake and
/// never acknowledges the shutdown's PING; and one that does acknowledge it, with a `Commit` whose request never
/// ends (its HEADERS and no body), so a call that no handler has started holds its connection.
///
/// This test waits 5 seconds of real time, by design: it is the one test of the bound the binary passes. The two
/// numbers are written out, not read from the server: 5 s is the SPEC's, and 15 s is this test's ceiling for the
/// bound, the close and a loaded machine. The time is counted from before the signal, so the stop cannot seem to
/// end early.
///
/// The close's commit is shown by a `Put` that no call committed: the seq its answer named is below the one a
/// read-only open finds after the exit. The binary keeps its background commits (an idle flush after 10 s), so
/// here that commit is one made after the answer, the close's unless ten seconds passed first; that it is the
/// close's is exact only in process, in the unit tests of `src/lib.rs`.
#[test]
fn a_stop_held_by_peers_that_never_end_closes_the_database_at_the_bound() {
    let context = "the bound";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = Server::start(&path, context);
    let (created, put) = a_collection_and_a_put_that_no_call_commits(&server, context);
    assert_eq!(put, created, "{context}: the put committed nothing");

    let silent = accepted(server.addr, "the peer that sends nothing");
    let mut preface_only = accepted(server.addr, "the peer that sends the preface");
    preface_only.write_all(PREFACE).unwrap();
    let handshake = |peer: &mut std::net::TcpStream| {
        peer.write_all(PREFACE).unwrap();
        peer.write_all(&frame(SETTINGS, 0, 0, &[])).unwrap();
        peer.write_all(&frame(SETTINGS, ACK, 0, &[])).unwrap();
    };
    let mut never_acknowledges = accepted(server.addr, "the peer that never acknowledges");
    handshake(&mut never_acknowledges);
    let mut unended_call = accepted(server.addr, "the peer whose call never ends");
    handshake(&mut unended_call);
    unended_call.write_all(&headers(1, "Commit")).unwrap();

    let signalled = Instant::now();
    server.signal("-TERM");
    // The fourth peer answers the shutdown: only its call holds its connection. The call must be one the server
    // took, or this peer would be a second one that only shook hands, and nothing here would show that a call
    // which has not ended holds the wait. So no frame ends its stream, and the GOAWAY that follows the
    // acknowledgement names stream 1 as the last one the server took.
    assert_eq!(
        acknowledge_the_shutdown(&mut unended_call, context),
        1,
        "{context}: the server did not take the call of the fourth peer"
    );
    let exit = server.exit();
    let took = signalled.elapsed();
    let log = server.log();

    assert_eq!(exit.code(), Some(0), "{context}: {log}");
    assert!(
        took >= Duration::from_secs(5),
        "{context}: the stop took {took:?}, less than the bound: {log}"
    );
    assert!(
        took < Duration::from_secs(15),
        "{context}: the stop took {took:?}: {log}"
    );
    assert!(
        log.contains("SIGTERM") && log.contains("stopped"),
        "{context}: {log}"
    );
    assert_eq!(
        log.matches(CUT_AT_THE_BOUND).count(),
        1,
        "{context}: one warning for the bound: {log}"
    );
    // The ceiling above leaves room for a longer bound (10 s would pass it). The warning prints the bound the
    // server used, so its text holds the value to the SPEC's 5 seconds with no timing.
    assert!(
        log.contains("connections are still open after 5s"),
        "{context}: the bound is 5 seconds: {log}"
    );
    assert!(!log.contains("panicked"), "{context}: {log}");

    let peers = [
        ("the peer that sent nothing", silent),
        ("the peer that sent the preface", preface_only),
        ("the peer that never acknowledged", never_acknowledges),
        ("the peer whose call never ended", unended_call),
    ];
    let mut endings = Vec::new();
    let mut frames_of_the_last = Vec::new();
    for (name, mut peer) in peers {
        let (ending, kinds) = read_to_the_end(&mut peer, name);
        endings.push(format!("{name} read {ending}"));
        frames_of_the_last = kinds;
    }
    // The call of the fourth peer was held to the end: the server neither answered nor reset it.
    assert!(
        !frames_of_the_last.iter().copied().any(ends_a_call),
        "{context}: the call was ended before its connection: frames of types {frames_of_the_last:?}"
    );

    // The database was closed: a read-only open finds the collection and the document that no call committed, at
    // a commit above the one the `Put` named (the close's commit), and the writer's lock is free.
    verify(&path, context);
    let found = on_disk(&path);
    assert_eq!(found.collection_names().unwrap(), ["kept"], "{context}");
    let committed = found.committed_seq().unwrap();
    assert!(
        committed > put,
        "{context}: no commit after the put: {put} -> {committed}"
    );
    let kept = found.collection("kept").unwrap();
    assert!(
        kept.get("left").unwrap().is_some(),
        "{context}: the document of the answered put is gone"
    );
    drop(found);
    let db = Db::open(&path).unwrap_or_else(|err| panic!("{context}: {err}"));
    db.close().unwrap();
    println!(
        "stop: {context}: exit 0 in {took:?}; {}",
        endings.join("; ")
    );
}
