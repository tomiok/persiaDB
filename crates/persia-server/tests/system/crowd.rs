//! Many peers that make the node hold something, beside clients that behave, on the binary (SPEC §12.2 "Load limits",
//! "Message sizes", §14; ROADMAP 13.0.34, 13.0.35, 13.0.47; ADR-0079 items 11, 12, 16).
//!
//! `unread` and `resources` hold one peer, or one message, to its rule. Here the rules are held under load: every place
//! comes back whatever ended its call, a slow client is not taken for a deaf one, an unread response does not hold a stop
//! past its time, and what many clients ask for at once is not what the server takes.
//!
//! Two ways not to read a response. A peer that never widens its windows leaves the bytes with the transport's flow
//! control; one that widens them and does not read its socket leaves the server in a write that does not end. The blob of
//! the first is 4 MiB, over its window of 65 535 bytes; that of the second is 16 MiB, over what the two sockets buffer.

use super::in_flight::{assert_cut_at_one_second, started_with, wait_for_the_signal};
use super::peer::{Peer, get_blob_request, prefixed, put_request};
use super::resources::peak_resident_kb;
use super::support::{message, raw, tls};
use super::*;

const MIB: usize = 1 << 20;

/// What a peer that never widens its windows reads of a response (RFC 9113 §6.9.2).
const WINDOW: usize = 65_535;

/// The most a cut may come after its time: a ceiling for a loaded machine, as in `unread`.
const CUT_CEILING: Duration = Duration::from_secs(15);

const NOTES: &str = "notes";

fn empty() -> proto::StatsRequest {
    proto::StatsRequest {}
}

fn is_transient(status: &Status) -> bool {
    status.code() == Code::Unavailable && error_code(status) == Some("PERSIA_TRANSIENT")
}

/// Which way a peer does not read its response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deaf {
    /// The windows stay as they are.
    AtItsWindow,
    /// The windows are open, and nobody reads the socket.
    AtItsSocket,
}

/// A server with a collection, [`NOTES`], and the two blobs.
struct Node {
    server: Server,
    path: std::path::PathBuf,
    small: (proto::BlobRef, Vec<u8>),
    large: (proto::BlobRef, Vec<u8>),
    tls: bool,
    context: String,
    _dir: tempfile::TempDir,
}

/// One `GetBlob` whose response is not read past its first window, and a time before the call.
struct Unread {
    peer: Peer,
    stream: u32,
    began: Instant,
}

impl Node {
    fn start(flags: &[&str], tls: bool, context: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let (cert, key) = (
            tls::fixture_path(tls::SERVER.0),
            tls::fixture_path(tls::SERVER.1),
        );
        let mut flags = flags.to_vec();
        if tls {
            flags.extend(["--tls-cert", cert.to_str().unwrap()]);
            flags.extend(["--tls-key", key.to_str().unwrap()]);
        }
        let server = started_with(&path, &flags, context);
        let runtime = support::Runtime::new();
        let mut client = if tls {
            tls::client(&runtime, server.addr)
        } else {
            runtime.client(server.addr)
        };
        runtime
            .within(LIMIT, client.create_collection(named(NOTES)))
            .unwrap();
        let mut rng = Rng::new(seed(), 0xC40D_0000);
        let [small, large] = [4 * MIB, 16 * MIB].map(|len| {
            let data = drawn_bytes(&mut rng, len);
            let answer = put_blob(&runtime, &mut client, blob_of(data.clone())).unwrap();
            (stored_reference(answer, &data, context), data)
        });
        Self {
            server,
            path,
            small,
            large,
            tls,
            context: context.to_owned(),
            _dir: dir,
        }
    }

    fn client(&self, runtime: &support::Runtime) -> Client {
        if self.tls {
            tls::client(runtime, self.server.addr)
        } else {
            runtime.client(self.server.addr)
        }
    }

    fn peer(&self) -> Peer {
        if self.tls {
            let by = tls::Peer {
                alpn: vec!["h2"],
                ..tls::Peer::default()
            };
            Peer::over_tls(self.server.addr, &by, &self.context)
        } else {
            Peer::connect(self.server.addr, &self.context)
        }
    }

    /// Asks for a blob on `peer` and reads one window of it: the stream, or nothing when the call was refused since every
    /// place was held.
    #[track_caller]
    fn ask(&self, peer: &mut Peer, how: Deaf) -> Option<u32> {
        let stream = peer.open("GetBlob", None);
        let blob = match how {
            Deaf::AtItsWindow => &self.small.0,
            Deaf::AtItsSocket => {
                peer.widen(stream, 1 << 26);
                &self.large.0
            }
        };
        peer.send(stream, &prefixed(&get_blob_request(blob)), true);
        let context = &self.context;
        let admitted = peer.has_data(stream, WINDOW);
        if admitted.unwrap_or_else(|err| panic!("{context}: the connection ended: {err}")) {
            return Some(stream);
        }
        let refused = peer.answer(stream).status(context);
        assert!(is_transient(&refused), "{context}: {refused:?}");
        None
    }

    /// A new peer with an unread response, which holds a place: asked for again while the limit refuses it, for at most
    /// [`LIMIT`]. The second value is how often it did.
    #[track_caller]
    fn unread(&self, how: Deaf) -> (Unread, usize) {
        let first = Instant::now();
        let mut refused = 0;
        loop {
            let mut peer = self.peer();
            let began = Instant::now();
            if let Some(stream) = self.ask(&mut peer, how) {
                let unread = Unread {
                    peer,
                    stream,
                    began,
                };
                return (unread, refused);
            }
            assert!(
                first.elapsed() < LIMIT,
                "{}: no place for {LIMIT:?}",
                self.context
            );
            refused += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The server has `places` places, no fewer and no more, once whatever held them is gone: that many unread responses are
    /// let in at the same time, and then a call is refused.
    ///
    /// The responses are cut at the request timeout, so an attempt that took longer shows nothing and is made again. A
    /// place that never came back makes every attempt take that long: the last response waits for the first one's cut.
    #[track_caller]
    fn assert_places(
        &self,
        places: usize,
        timeout: Duration,
        runtime: &support::Runtime,
        other: &mut Client,
    ) {
        let context = &self.context;
        for _ in 0..load::ATTEMPTS {
            let began = Instant::now();
            let held: Vec<_> = (0..places)
                .map(|_| self.unread(Deaf::AtItsWindow).0)
                .collect();
            let beyond = runtime.within(LIMIT, other.stats(empty())).err();
            // The first one's clock starts after `began`: within the timeout none of them was cut.
            let took = began.elapsed();
            drop(held);
            if took < timeout {
                assert!(
                    beyond.as_ref().is_some_and(is_transient),
                    "{context}: a call beside {places} unread responses, the limit: {beyond:?}"
                );
                return;
            }
        }
        panic!(
            "{context}: {places} calls were never let in together within {timeout:?}: a place did not come back, or the \
             machine is too slow to ask for {places} responses in that time"
        );
    }

    /// [`Node::ask`] on `peer`, again while the limit refuses it: a place of a peer that has gone may still be on its way
    /// back. The stream, and a time before the call that was let in.
    #[track_caller]
    fn ask_until_admitted(&self, peer: &mut Peer) -> (u32, Instant) {
        let first = Instant::now();
        loop {
            let began = Instant::now();
            if let Some(stream) = self.ask(peer, Deaf::AtItsWindow) {
                return (stream, began);
            }
            assert!(first.elapsed() < LIMIT, "{}: no place", self.context);
        }
    }

    /// The next call of `other` is served once the server has seen the peers go.
    #[track_caller]
    fn assert_served(&self, runtime: &support::Runtime, other: &mut Client) {
        let began = Instant::now();
        while let Err(status) = runtime.within(LIMIT, other.stats(empty())) {
            assert!(
                is_transient(&status) && began.elapsed() < CUT_CEILING,
                "{}: {status:?}",
                self.context
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Unread {
    /// The connection ended, `timeout` after the call or later. A peer that must not read its socket learns it from a write:
    /// it writes nothing until `timeout` after its call. The server's time counts from its answer, a little later, so a write
    /// may be what wakes the connection; that the timer alone does it is shown by the places that come back meanwhile
    /// (`a_peer_that_opens_its_windows_and_reads_nothing_is_ended_at_the_request_timeout`).
    #[track_caller]
    fn until_cut(mut self, how: Deaf, timeout: Duration, context: &str) -> Duration {
        match how {
            Deaf::AtItsWindow => {
                self.peer.until_closed();
            }
            Deaf::AtItsSocket => {
                std::thread::sleep(timeout.saturating_sub(self.began.elapsed()));
                while self.peer.ping_unread().is_ok() && self.began.elapsed() < CUT_CEILING {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        let took = self.began.elapsed();
        assert!(
            (timeout..CUT_CEILING).contains(&took),
            "{context}: {how:?}: ended after {took:?}, at a request timeout of {timeout:?}"
        );
        took
    }
}

/// The sockets the process `pid` has open.
fn sockets(pid: u32) -> usize {
    let is_socket = |entry: std::io::Result<std::fs::DirEntry>| {
        // A descriptor may be closed between the listing and the read of its link.
        let link = entry.and_then(|entry| std::fs::read_link(entry.path()));
        link.is_ok_and(|to| to.to_string_lossy().starts_with("socket:"))
    };
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .map(is_socket)
        .filter(|is_socket| *is_socket)
        .count()
}

/// Every document of `ids` is in the file, which nobody holds any more.
fn assert_in_the_file(path: &Path, ids: &[String], context: &str) {
    verify(path, context);
    let db = Db::open(path).unwrap_or_else(|err| panic!("{context}: {err}"));
    let notes = db.collection(NOTES).unwrap();
    for id in ids {
        let found = notes.get_json(id).unwrap();
        assert_eq!(found, Some(bare(id)), "{context}: lost {id:?}");
    }
    db.close().unwrap();
}

/// Takes its peer off the count when it goes: also when its thread panics, so that the loops that wait for the last end.
struct Ends<'a>(&'a AtomicUsize);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the clients that read got while the deaf peers were there.
#[derive(Default)]
struct Read {
    /// The documents of the answered `Put`s.
    ids: Vec<String>,
    blobs: usize,
    refused: usize,
}

/// `call`, again while the limit refuses it, or when it failed after `timeout` or longer: a machine that stalled for that
/// long keeps a client from reading, or a write from its turn, and the server is right to end the call. One that
/// failed sooner fails the test. A `Put` sent again puts the same documents.
async fn admitted<T, F>(
    refused: &mut usize,
    timeout: Duration,
    context: &str,
    mut call: impl FnMut() -> F,
) -> tonic::Response<T>
where
    F: Future<Output = Result<tonic::Response<T>, Status>>,
{
    let began = Instant::now();
    loop {
        let called = Instant::now();
        match call().await {
            Ok(answer) => return answer,
            Err(status) => assert!(
                (is_transient(&status) || called.elapsed() >= timeout) && began.elapsed() < LIMIT,
                "{context}: after {:?}: {status:?}",
                called.elapsed()
            ),
        }
        *refused += 1;
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// A client that puts streams of three messages and reads what it put, until no deaf peer is left.
async fn writes(
    client: Client,
    deaf: Arc<AtomicUsize>,
    timeout: Duration,
    context: String,
) -> Read {
    let mut read = Read::default();
    for step in 0_u64.. {
        if deaf.load(Ordering::SeqCst) == 0 {
            break;
        }
        let ids: Vec<String> = (0..3).map(|n| format!("w{step}-{n}")).collect();
        let put = || {
            let messages = ids.iter().map(|id| putting(NOTES, vec![bare(id)]));
            let messages = support::sent(messages.collect::<Vec<_>>());
            let mut client = client.clone();
            async move { client.put(messages).await }
        };
        admitted(&mut read.refused, timeout, &context, put).await;
        let last = ids.last().unwrap().clone();
        let get = || {
            let (mut client, request) = (client.clone(), getting(NOTES, &last));
            async move { client.get(request).await }
        };
        let got = admitted(&mut read.refused, timeout, &context, get).await;
        assert_eq!(
            got.into_inner().document_json,
            Some(bare(&last)),
            "{context}"
        );
        read.ids.extend(ids);
    }
    read
}

/// A client that reads the small blob again and again, whole, until no deaf peer is left.
async fn reads(
    client: Client,
    (reference, data): (proto::BlobRef, Vec<u8>),
    deaf: Arc<AtomicUsize>,
    timeout: Duration,
    context: String,
) -> Read {
    let mut read = Read::default();
    while deaf.load(Ordering::SeqCst) > 0 {
        let get = || {
            let (mut client, request) = (client.clone(), getting_blob(&reference));
            async move { client.get_blob(request).await }
        };
        let got = admitted(&mut read.refused, timeout, &context, get).await;
        assert!(got.into_inner().data == data, "{context}: not the blob");
        read.blobs += 1;
    }
    read
}

/// A `Put` stream that is open for as long as a deaf peer is left, with a message every 100 ms: no wait of it is near
/// the timeout, though the stream outlives it.
async fn streams(mut client: Client, deaf: Arc<AtomicUsize>, context: String) -> Read {
    let (sender, messages) = support::fed();
    let call = tokio::spawn(async move { client.put(messages).await });
    let mut ids = Vec::new();
    while deaf.load(Ordering::SeqCst) > 0 {
        let id = format!("s{}", ids.len());
        // An error is the call ended, and the call says why.
        if sender.send(putting(NOTES, vec![bare(&id)])).is_err() {
            break;
        }
        ids.push(id);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    drop(sender);
    let answer = call.await.unwrap();
    answer.unwrap_or_else(|status| panic!("{context}: the stream: {status:?}"));
    Read {
        ids,
        ..Read::default()
    }
}

/// How a slow peer's read of one response ended.
enum Slow {
    Whole,
    /// Every place was held.
    Refused,
    /// The connection ended this long after the call.
    Cut(Duration),
}

/// Reads the small blob on `peer` in eight parts with 100 ms between them: 0.8 s at least.
fn read_slowly(node: &Node, peer: &mut Peer) -> Slow {
    const PARTS: usize = 8;
    let context = &node.context;
    let began = Instant::now();
    let Some(stream) = node.ask(peer, Deaf::AtItsWindow) else {
        return Slow::Refused;
    };
    let data = &node.small.1;
    // More than the message in all, so that the connection's window does not shrink from one response to the next.
    let part = data.len() / PARTS + 64;
    for read in 1..=PARTS {
        std::thread::sleep(Duration::from_millis(100));
        let next = peer
            .try_widen(stream, u32::try_from(part).unwrap())
            .and_then(|()| peer.has_data(stream, (read * part).min(data.len())));
        match next {
            Ok(more) => assert!(more, "{context}: the stream ended early"),
            Err(_) => return Slow::Cut(began.elapsed()),
        }
    }
    let answer = peer.answer(stream);
    assert_eq!(answer.status(context).code(), Code::Ok, "{context}");
    // Five bytes of prefix, one of the tag of `data`, four of its length.
    let sent = answer.data.get(10..10 + data.len());
    assert!(
        sent == Some(data.as_slice()),
        "{context}: not the blob's bytes"
    );
    Slow::Whole
}

/// A slow peer that reads response after response on one connection until no deaf peer is left and the connection has
/// lived for twice the timeout: a time that were the connection's, or the first response's, would cut it. It is cut only if
/// the machine kept it from reading for the timeout, and then starts again. Returns the responses it read whole.
fn reads_slowly(node: &Node, deaf: &AtomicUsize, timeout: Duration) -> usize {
    let mut whole = 0;
    for _ in 0..load::ATTEMPTS {
        let mut peer = node.peer();
        let connected = Instant::now();
        loop {
            match read_slowly(node, &mut peer) {
                Slow::Whole => whole += 1,
                Slow::Refused => std::thread::sleep(Duration::from_millis(1)),
                Slow::Cut(took) => {
                    assert!(
                        took >= timeout,
                        "{}: a peer that read was cut after {took:?}",
                        node.context
                    );
                    break;
                }
            }
            if deaf.load(Ordering::SeqCst) == 0 && connected.elapsed() >= 2 * timeout {
                return whole;
            }
        }
    }
    panic!("{}: no connection of a slow peer lasted", node.context);
}

/// What a deaf peer does with its unread response.
const ENDINGS: u64 = 4;

/// One deaf peer after another: two responses that each end in one of the four ways, the first by `me`, so every run has
/// each. Returns how often the limit refused it.
fn is_deaf(node: &Node, me: u64, timeout: Duration) -> usize {
    let mut rng = Rng::new(seed(), 0xDEAF_0000 | me);
    let mut refused = 0;
    for round in 0..2 {
        let ending = if round == 0 {
            me % ENDINGS
        } else {
            rng.below(ENDINGS)
        };
        let how = if ending == 1 {
            Deaf::AtItsSocket
        } else {
            Deaf::AtItsWindow
        };
        let (mut unread, tries) = node.unread(how);
        refused += tries;
        if ending < 2 {
            unread.until_cut(how, timeout, &node.context);
            continue;
        }
        std::thread::sleep(Duration::from_millis(rng.below(300)));
        if ending == 2 {
            unread.peer.cancel(unread.stream);
            // The connection goes on: its next call is let in, or refused by the limit.
            // The response took the connection's window: a client's library gives it back when it cancels.
            let next = unread.peer.open("Stats", None);
            unread.peer.widen(next, 1 << 16);
            unread.peer.send(next, &prefixed(&[]), true);
            let next = unread.peer.answer(next).status(&node.context);
            assert!(
                next.code() == Code::Ok || is_transient(&next),
                "{}: {next:?}",
                node.context
            );
        }
    }
    refused
}

/// ROADMAP 13.0.47 under load, `--max-concurrent-requests 12 --request-timeout 5`: eight deaf peers beside four clients
/// that read, each with one call at a time, so there is a place for each.
///
/// The deaf ones read one window of a response and then wait to be cut (at their window, or at their socket), give the
/// call up, or go away. Beside them one client puts streams and reads them back, one reads a blob of 4 MiB, one keeps a
/// `Put` stream open, and one reads that blob slowly, over 0.8 s of its 5, again and again on one connection. All that these
/// read is right and none of them is cut. A refusal is theirs only for the moment between a peer's end and its place's,
/// so they call again.
///
/// Then the places are counted: twelve unread responses are let in at once and a thirteenth call is not. One place that was
/// lost, or given back twice, by any of the endings fails that. And the server has no socket more than it had.
///
/// Five seconds, and not the two of the tests beside it: the open stream has no second try, and a sync of this suite was
/// seen to take that long on a busy disk (ROADMAP 13.0.49).
#[test]
fn deaf_peers_beside_clients_that_read_cost_no_place_and_cut_nobody_else() {
    const PLACES: usize = 12;
    const DEAF: u64 = 8;
    let timeout = Duration::from_secs(5);
    let context = format!("seed {}, deaf peers", seed());
    let flags = ["--max-concurrent-requests", "12", "--request-timeout", "5"];
    let node = Node::start(&flags, false, &context);
    let pid = node.server.process.child.id();
    let once = support::Runtime::new();
    let mut other = node.client(&once);
    once.within(LIMIT, other.stats(empty())).unwrap();
    // The connection that made the blobs may still be ending.
    let settled = Instant::now();
    let mut idle = sockets(pid);
    while settled.elapsed() < Duration::from_millis(100) {
        idle = idle.min(sockets(pid));
        std::thread::sleep(Duration::from_millis(5));
    }

    let clients = clients_runtime();
    let connected = || reading_blobs(clients.block_on(connect(node.server.addr)).unwrap());
    let deaf = Arc::new(AtomicUsize::new(usize::try_from(DEAF).unwrap()));
    let left = || Arc::clone(&deaf);
    let began = Instant::now();
    let reading = [
        clients.spawn(streams(connected(), left(), format!("{context}, a stream"))),
        clients.spawn(writes(
            connected(),
            left(),
            timeout,
            format!("{context}, a writer"),
        )),
        clients.spawn(reads(
            connected(),
            node.small.clone(),
            left(),
            timeout,
            format!("{context}, a reader"),
        )),
    ];
    let (refused, slow) = std::thread::scope(|scope| {
        let slow = scope.spawn(|| reads_slowly(&node, &deaf, timeout));
        let peers: Vec<_> = (0..DEAF)
            .map(|me| {
                let (node, deaf) = (&node, &deaf);
                scope.spawn(move || {
                    let _ends = Ends(deaf);
                    is_deaf(node, me, timeout)
                })
            })
            .collect();
        let refused: usize = peers.into_iter().map(|peer| peer.join().unwrap()).sum();
        (refused, slow.join().unwrap())
    });
    let mut ids = Vec::new();
    let (mut blobs, mut again) = (0, 0);
    for client in reading {
        let read = clients
            .block_on(async { tokio::time::timeout(LIMIT, client).await })
            .unwrap_or_else(|_| panic!("{context}: a client did not end"))
            .unwrap_or_else(|panic| panic!("{context}: a client failed: {panic}"));
        ids.extend(read.ids);
        blobs += read.blobs;
        again += read.refused;
    }
    drop(clients);
    let took = began.elapsed();
    assert!(
        blobs > 0 && slow > 0 && !ids.is_empty(),
        "{context}: {blobs} blobs read, {slow} slowly, {} documents put",
        ids.len()
    );

    node.assert_places(PLACES, timeout, &once, &mut other);
    node.assert_served(&once, &mut other);
    let gone = Instant::now();
    while sockets(pid) > idle {
        assert!(
            gone.elapsed() < CUT_CEILING,
            "{context}: {} sockets, {idle} before the peers",
            sockets(pid)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    println!(
        "crowd: {context}: {DEAF} deaf peers of two responses each in {took:?} ({refused} of their calls refused), \
         beside them {} documents put, {blobs} blobs read, {slow} read slowly ({again} calls refused); the peak \
         resident memory is {} kB",
        ids.len(),
        peak_resident_kb(pid)
    );
    drop((other, once));
    let Node {
        server,
        path,
        _dir: dir,
        ..
    } = node;
    server.stop_cleanly(&context);
    assert_in_the_file(&path, &ids, &context);
    drop(dir);
}

/// ROADMAP 13.0.47: the peer whose windows are open and who does not read its socket, with three responses of
/// 16 MiB on one connection. The server's write does not end, so only the connection's own timer can wake it: nothing
/// arrives. `--max-concurrent-requests 3 --request-timeout 5`: every call of another client is refused for the five seconds,
/// and then it is served, though the peer has not read or written a byte since it opened its windows; and the three
/// places are back. In cleartext and over TLS.
#[test]
fn a_peer_that_opens_its_windows_and_reads_nothing_is_ended_at_the_request_timeout() {
    // The three responses must begin, and the windows open, within it.
    let timeout = Duration::from_secs(5);
    std::thread::scope(|scope| {
        for tls in [false, true] {
            scope.spawn(move || {
                let context = if tls {
                    "at its socket, TLS"
                } else {
                    "at its socket, cleartext"
                };
                let flags = ["--max-concurrent-requests", "3", "--request-timeout", "5"];
                let node = Node::start(&flags, tls, context);
                let runtime = support::Runtime::new();
                let mut other = node.client(&runtime);
                let mut peer = node.peer();
                let began = Instant::now();
                let request = prefixed(&get_blob_request(&node.large.0));
                let streams = [(); 3].map(|()| {
                    let stream = peer.open("GetBlob", None);
                    peer.send(stream, &request, true);
                    stream
                });
                // Each response has begun, and none can end in the windows as they are. Only then are they opened.
                for stream in streams {
                    peer.until_head(stream);
                    assert!(!peer.has_answered(stream), "{context}: refused");
                }
                for stream in streams {
                    peer.widen(stream, 1 << 26);
                }
                let mut refused = 0;
                let free = loop {
                    match runtime.within(LIMIT, other.stats(empty())) {
                        Ok(_) => break began.elapsed(),
                        Err(status) => assert!(is_transient(&status), "{context}: {status:?}"),
                    }
                    refused += 1;
                    assert!(
                        began.elapsed() < CUT_CEILING,
                        "{context}: the places are still held"
                    );
                    std::thread::sleep(Duration::from_millis(5));
                };
                assert!(
                    free >= timeout,
                    "{context}: a place was free after {free:?}, {refused} calls refused"
                );
                let [stream, ..] = streams;
                let unread = Unread {
                    peer,
                    stream,
                    began,
                };
                unread.until_cut(Deaf::AtItsSocket, timeout, context);
                node.assert_places(3, timeout, &runtime, &mut other);
                node.assert_served(&runtime, &mut other);
                drop((other, runtime));
                node.server.stop_cleanly(context);
            });
        }
    });
}

/// What a connection's `Put` stream sent beside its unread response.
struct Beside {
    sent: Vec<String>,
    /// The longest time between two messages.
    pause: Duration,
}

impl Beside {
    /// The first message of a `Put` stream on `peer`: its document is there before anything else is asked. A stream that the
    /// limit refused, since a place of a peer that has gone was not back yet, is opened again.
    fn open(
        node: &Node,
        peer: &mut Peer,
        runtime: &support::Runtime,
        other: &mut Client,
        prefix: &str,
    ) -> (Self, u32) {
        let context = &node.context;
        let began = Instant::now();
        loop {
            let stream = peer.open("Put", None);
            let mut beside = Self {
                sent: Vec::new(),
                pause: Duration::ZERO,
            };
            beside.next(peer, stream, prefix).unwrap();
            let id = beside.sent.first().unwrap();
            // The answer of a refused stream is among the frames that some acknowledgement of a PING comes after.
            while !peer.has_answered(stream) {
                match runtime.within(LIMIT, other.get(getting(NOTES, id))) {
                    Ok(got) if got.get_ref().document_json.is_some() => return (beside, stream),
                    Ok(_) => {}
                    Err(status) => assert!(is_transient(&status), "{context}: {status:?}"),
                }
                assert!(began.elapsed() < LIMIT, "{context}: {id} is not there");
                peer.round_trip();
            }
            let refused = peer.answer(stream).status(context);
            assert!(is_transient(&refused), "{context}: {refused:?}");
            peer.end_refused(stream);
        }
    }

    fn next(&mut self, peer: &mut Peer, stream: u32, prefix: &str) -> std::io::Result<()> {
        let id = format!("{prefix}{:04}", self.sent.len());
        peer.try_send(stream, &prefixed(&put_request(NOTES, &[bare(&id)])), false)?;
        self.sent.push(id);
        Ok(())
    }

    /// A message every 50 ms while `more`, or until the connection has ended.
    fn feed(
        &mut self,
        peer: &mut Peer,
        stream: u32,
        prefix: &str,
        more: impl Fn() -> bool,
    ) -> std::io::Result<()> {
        let mut last = Instant::now();
        while more() {
            std::thread::sleep(Duration::from_millis(50));
            self.next(peer, stream, prefix)?;
            self.pause = self.pause.max(last.elapsed());
            last = Instant::now();
        }
        Ok(())
    }
}

/// SPEC §12.2 "Load limits": an unread response "ends the connection, with every other call on it". On one connection, a
/// `Put` stream that gets a message every 50 ms and an unread response, at a limit of two calls and a timeout of two seconds.
///
/// - The response is given up after half the timeout: the stream goes on past the time the response had, ends when its
///   client ends it, and every document is there.
/// - The response stays unread: the connection ends at its time, not before, and the stream with it, unanswered. What it put
///   is a prefix of what was sent.
///
/// After each both places are back.
#[test]
fn a_put_stream_beside_an_unread_response_lives_if_that_is_given_up_and_ends_with_it() {
    let timeout = Duration::from_secs(2);
    let flags = ["--max-concurrent-requests", "2", "--request-timeout", "2"];
    let node = Node::start(&flags, false, "a stream beside");
    let context = &node.context;
    let runtime = support::Runtime::new();
    let mut other = node.client(&runtime);
    let mut kept = Vec::new();

    let mut given_up = false;
    for attempt in 0..load::ATTEMPTS {
        let prefix = format!("g{attempt}-");
        let mut peer = node.peer();
        let (mut beside, stream) = Beside::open(&node, &mut peer, &runtime, &mut other, &prefix);
        let (unread, began) = node.ask_until_admitted(&mut peer);
        let refused = runtime.within(LIMIT, other.stats(empty())).err();
        assert!(
            began.elapsed() >= timeout || refused.as_ref().is_some_and(is_transient),
            "{context}: a third call: {refused:?}"
        );
        let half = beside.feed(&mut peer, stream, &prefix, || began.elapsed() < timeout / 2);
        // A machine that stalled past the timeout ended the stream, or the connection, and not the server.
        if began.elapsed() >= timeout || beside.pause >= timeout {
            continue;
        }
        half.unwrap_or_else(|err| panic!("{context}: the connection ended early: {err}"));
        let given = peer.try_cancel(unread);
        let in_time = began.elapsed() < timeout;
        let rest = given.and_then(|()| {
            // The connection's own window is what the response took: the stream's answer needs some of it.
            peer.try_widen(stream, 1 << 16)?;
            beside.feed(&mut peer, stream, &prefix, || {
                began.elapsed() < timeout + timeout / 2
            })
        });
        if !in_time || beside.pause >= timeout {
            continue;
        }
        rest.unwrap_or_else(|err| panic!("{context}: given up, and the connection ended: {err}"));
        peer.send(stream, &[], true);
        let status = peer.answer(stream).status(context);
        assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
        kept.extend(beside.sent);
        given_up = true;
        break;
    }
    assert!(given_up, "{context}: the machine stalled every attempt");
    node.assert_places(2, timeout, &runtime, &mut other);
    node.assert_served(&runtime, &mut other);

    let mut peer = node.peer();
    let (mut beside, stream) = Beside::open(&node, &mut peer, &runtime, &mut other, "u-");
    let (_, began) = node.ask_until_admitted(&mut peer);
    let fed = beside.feed(&mut peer, stream, "u-", || began.elapsed() < CUT_CEILING);
    let took = began.elapsed();
    assert!(
        fed.is_err() && took >= timeout,
        "{context}: unread: the connection ended after {took:?}: {fed:?}"
    );
    node.assert_places(2, timeout, &runtime, &mut other);
    node.assert_served(&runtime, &mut other);

    let found = search(&runtime, &mut other, NOTES, EVERY_DOCUMENT).unwrap();
    let put: Vec<String> = hit_ids(&found)
        .into_iter()
        .filter(|id| id.starts_with("u-"))
        .collect();
    // More than the first: the server went on reading the stream beside the response it could not send.
    assert!(
        put.len() > 1 && beside.sent.starts_with(&put),
        "{context}: the stream left {put:?} of {} messages",
        beside.sent.len()
    );
    kept.extend(put);
    println!(
        "crowd: {context}: cut after {took:?} with {} messages sent",
        beside.sent.len()
    );
    drop((other, runtime));
    let Node {
        server,
        path,
        _dir: dir,
        ..
    } = node;
    server.stop_cleanly("a stream beside");
    assert_in_the_file(&path, &kept, "a stream beside");
    drop(dir);
}

/// How a stop with unread responses ends.
#[derive(Debug, Clone, Copy)]
enum Stop {
    /// `--shutdown-timeout 1`, and the responses have 300 s.
    ItsBound,
    /// A second signal, long before a bound of ten minutes.
    TheSecondSignal,
    /// The responses' time, two seconds, long before that bound.
    TheRequestTimeout,
}

/// Responses that nobody reads do not hold a stop past its time (SPEC §14, §12.2 "Load limits"; ROADMAP 13.0.47): two
/// peers, one at its window with an open `Put` stream on the same connection, one at its socket, when SIGTERM comes. The
/// server ends, status 0, at the stop bound; at a second signal; and, with a bound of ten minutes, once the responses
/// are cut at the request timeout, which counts as no cut of the stop's. The document the stream put and the ones of an
/// answered `Put` are in the file.
#[test]
fn a_stop_with_unread_responses_ends_at_the_first_of_its_bounds() {
    std::thread::scope(|scope| {
        for ends in [
            Stop::ItsBound,
            Stop::TheSecondSignal,
            Stop::TheRequestTimeout,
        ] {
            scope.spawn(move || stopped_unread(ends));
        }
    });
}

fn stopped_unread(ends: Stop) {
    let context = format!("a stop with unread responses, {ends:?}");
    let timeout = Duration::from_secs(2);
    let flags: &[&str] = match ends {
        Stop::ItsBound => &["--shutdown-timeout", "1"],
        Stop::TheSecondSignal => &["--shutdown-timeout", "600"],
        Stop::TheRequestTimeout => &["--shutdown-timeout", "600", "--request-timeout", "2"],
    };
    let mut node = Node::start(flags, false, &context);
    let runtime = support::Runtime::new();
    let mut other = node.client(&runtime);
    let mut kept: Vec<String> = (0..20).map(|n| format!("d{n}")).collect();
    let texts = kept.iter().map(|id| bare(id)).collect();
    put(&runtime, &mut other, vec![putting(NOTES, texts)]).unwrap();
    let mut peer = node.peer();
    let (beside, _) = Beside::open(&node, &mut peer, &runtime, &mut other, "open");
    kept.extend(beside.sent);
    drop((other, runtime));
    let began = Instant::now();
    node.ask(&mut peer, Deaf::AtItsWindow).unwrap();
    let (at_its_socket, _) = node.unread(Deaf::AtItsSocket);

    let signalled = Instant::now();
    node.server.signal("-TERM");
    if matches!(ends, Stop::TheSecondSignal) {
        wait_for_the_signal(&node.server, &context);
        node.server.signal("-TERM");
    }
    let exit = node.server.exit();
    let (took, since) = (signalled.elapsed(), began.elapsed());
    let log = node.server.log();
    match ends {
        Stop::ItsBound => assert_cut_at_one_second(exit, took, &log, &context),
        Stop::TheSecondSignal | Stop::TheRequestTimeout => {
            assert_eq!(exit.code(), Some(0), "{context}: {log}");
            assert!(took < STOP_CEILING, "{context}: {took:?}: {log}");
            assert!(
                log.contains("stopped") && !log.contains("panicked"),
                "{context}: {log}"
            );
        }
    }
    if matches!(ends, Stop::TheRequestTimeout) {
        assert!(
            since >= timeout && !log.contains(CUT_AT_THE_BOUND),
            "{context}: {since:?} after the first response: {log}"
        );
    }
    println!("crowd: {context}: ended {took:?} after the signal");
    drop((peer, at_its_socket));
    assert_in_the_file(&node.path, &kept, &context);
    let db = Db::open(&node.path).unwrap();
    for (reference, data) in [&node.small, &node.large] {
        let read = blob_in(&db, reference).unwrap();
        assert!(read == *data, "{context}: {reference:?} in the file");
    }
    db.close().unwrap();
}

/// A client whose every call is within every limit: one round alone, then, once `first` lets it on, one round at least
/// beside the clients that ask too much, and more until `done`. In a round it puts a document and a blob, reads both,
/// and searches. Every answer is right and none is a refusal. Returns how long each call took.
async fn behaves(
    addr: SocketAddr,
    me: u64,
    first: Arc<tokio::sync::Barrier>,
    done: Arc<AtomicUsize>,
) -> Vec<Duration> {
    let context = format!("a client within the limits, {me}");
    let mut client = connect(addr).await.unwrap();
    let mut rng = Rng::new(seed(), 0x600D_0000 | me);
    let mut times = Vec::new();
    for step in 0_u64.. {
        if step == 1 {
            first.wait().await;
        }
        if step > 1 && done.load(Ordering::SeqCst) == 0 {
            break;
        }
        let id = format!("good{me}-{step}");
        let sent = Instant::now();
        let message = putting("good", vec![at_version(&id, step)]);
        let put = client.put(support::sent(vec![message])).await;
        put.unwrap_or_else(|status| panic!("{context}: {status:?}"));
        times.push(sent.elapsed());

        let sent = Instant::now();
        let got = client.get(getting("good", &id)).await;
        let got = got
            .unwrap_or_else(|status| panic!("{context}: {status:?}"))
            .into_inner()
            .document_json;
        assert_eq!(got, Some(at_version(&id, step)), "{context}");
        times.push(sent.elapsed());

        let sent = Instant::now();
        let found = client.search(searching("good", r#"{"limit": 1}"#, 0)).await;
        let found = found
            .unwrap_or_else(|status| panic!("{context}: {status:?}"))
            .into_inner()
            .response_json;
        assert_eq!(hit_ids(&found).len(), 1, "{context}: {found}");
        times.push(sent.elapsed());

        let data = drawn_bytes(&mut rng, 20_000);
        let sent = Instant::now();
        let put = client.put_blob(blob_of(data.clone())).await;
        let reference = stored_reference(
            put.unwrap_or_else(|status| panic!("{context}: {status:?}"))
                .into_inner(),
            &data,
            &context,
        );
        times.push(sent.elapsed());
        let sent = Instant::now();
        let read = client.get_blob(getting_blob(&reference)).await;
        let read = read
            .unwrap_or_else(|status| panic!("{context}: {status:?}"))
            .into_inner()
            .data;
        assert!(read == data, "{context}: not the blob");
        times.push(sent.elapsed());
    }
    times
}

/// Runs `asking` beside three clients that behave, each of which had a whole round before: how much the server's peak memory grew, in kB, and how many calls those
/// clients made, with the median, the 99th percentile and the longest of their times.
fn growth_beside_clients<T: Send + 'static>(
    clients: &tokio::runtime::Runtime,
    server: &Server,
    asking: Vec<impl Future<Output = T> + Send + 'static>,
    context: &str,
) -> (u64, String) {
    let pid = server.process.child.id();
    let before = peak_resident_kb(pid);
    let running = Arc::new(AtomicUsize::new(1));
    let first = Arc::new(tokio::sync::Barrier::new(4));
    let good: Vec<_> = (0..3)
        .map(|me| {
            let (first, running) = (Arc::clone(&first), Arc::clone(&running));
            clients.spawn(behaves(server.addr, me, first, running))
        })
        .collect();
    clients
        .block_on(async { tokio::time::timeout(LIMIT, first.wait()).await })
        .unwrap_or_else(|_| panic!("{context}: a client within the limits had no whole round"));
    let asking: Vec<_> = asking.into_iter().map(|asks| clients.spawn(asks)).collect();
    for client in asking {
        clients
            .block_on(async { tokio::time::timeout(LIMIT, client).await })
            .unwrap_or_else(|_| panic!("{context}: a client that asks too much did not end"))
            .unwrap_or_else(|panic| panic!("{context}: {panic}"));
    }
    let grown = peak_resident_kb(pid) - before;
    running.store(0, Ordering::SeqCst);
    let mut times: Vec<Duration> = good
        .into_iter()
        .flat_map(|client| {
            clients
                .block_on(async { tokio::time::timeout(LIMIT, client).await })
                .unwrap_or_else(|_| panic!("{context}: a client did not end"))
                .unwrap_or_else(|panic| panic!("{context}: {panic}"))
        })
        .collect();
    // Three clients, two rounds at least, five calls in each.
    assert!(times.len() >= 30, "{context}: {} calls", times.len());
    times.sort_unstable();
    let at = |percent: usize| *times.get((times.len() - 1) * percent / 100).unwrap();
    let line = format!(
        "{} calls, p50 {:?}, p99 {:?}, longest {:?}",
        times.len(),
        at(50),
        at(99),
        at(100)
    );
    (grown, line)
}

/// ROADMAP 13.0.34 and 13.0.35 with many clients at once, beside clients that stay within every limit: what the server
/// takes for a request it refuses is bounded for each of them, so the sum is.
///
/// A database with 512 documents of 64 KiB is opened by a new server with `--max-response-bytes 1048576` (the peak of a
/// process is of its whole life). First six clients ask, three times each, for all of them, a page of 32 times the limit,
/// plain and relaxed. Then six clients send, twice each, a message of the default request limit, 17 MiB, that is nothing but
/// small entries, in the three shapes. Every one of these calls is refused with its code, and every call of the three
/// clients beside them is answered, with the right answer.
///
/// The ceilings are what one such call is held to alone (16 MiB for a page in `limits`, twice the message and 8 MiB in
/// `resources`), times the clients that ask, and 32 MiB for the ones that behave.
#[test]
fn clients_that_ask_for_too_much_at_once_take_a_bounded_memory_and_disturb_nobody() {
    const ASKING: usize = 6;
    const DOCUMENTS: usize = 512;
    const REQUEST: usize = 17 << 20;
    const GOOD_KB: u64 = 32 << 10;
    let context = "too much at once";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    {
        let server = Server::start(&path, context);
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let schema_json = r#"{"name": "notes", "fields": {"s": {"type": "stored"}}}"#.to_owned();
        for create in [
            proto::CreateCollectionRequest { schema_json },
            versioned("good"),
        ] {
            runtime
                .within(LIMIT, client.create_collection(create))
                .unwrap();
        }
        let filler = "s".repeat(64 << 10);
        let document = |n| format!(r#"{{"id":"d{n:04}","s":"{filler}"}}"#);
        let messages = (0..DOCUMENTS / 64)
            .map(|m| putting(NOTES, (0..64).map(|d| document(m * 64 + d)).collect()));
        put(&runtime, &mut client, messages.collect()).unwrap();
        drop((client, runtime));
        server.stop_cleanly(context);
    }

    let server = started_with(&path, &["--max-response-bytes", "1048576"], context);
    let addr = server.addr;
    let clients = clients_runtime();
    // The clients that behave alone first: what they and a first page take is not the others'.
    let warm = async move {
        let mut client = connect(addr).await.unwrap();
        for request in [r#"{"limit": 1}"#, r#"{"relax": false, "limit": 1}"#] {
            for _ in 0..20 {
                client.search(searching(NOTES, request, 0)).await.unwrap();
            }
        }
    };
    let (_, alone) = growth_beside_clients(&clients, &server, vec![warm], context);

    let pages = (0..ASKING).map(|me| async move {
        let mut client = connect(addr).await.unwrap();
        for step in 0..3 {
            let relax = (me + step) % 2 == 0;
            let request = format!(r#"{{"relax": {relax}, "limit": {DOCUMENTS}}}"#);
            let page = client.search(searching(NOTES, &request, 0)).await;
            let refused = page.err();
            assert!(
                refused
                    .as_ref()
                    .is_some_and(|status| status.code() == Code::ResourceExhausted
                        && error_code(status) == Some("PERSIA_LIMIT")),
                "{request}: {refused:?}"
            );
        }
    });
    let (pages_kb, beside_pages) =
        growth_beside_clients(&clients, &server, pages.collect(), context);

    let shapes = [
        ("Put", "\x12\x00", Code::ResourceExhausted),
        ("PutBlob", "\x1a\x00", Code::InvalidArgument),
        ("GetBlob", "\x0a\x02\x2a\x00", Code::InvalidArgument),
    ]
    .map(|(call, entry, code)| (call, message(&entry.repeat(REQUEST / entry.len())), code));
    let entries = (0..ASKING).map(|me| {
        let (call, body, code) = shapes[me % shapes.len()].clone();
        async move {
            let endpoint = Endpoint::from_shared(format!("http://{addr}")).unwrap();
            let mut channel = endpoint.connect().await.unwrap();
            let path = format!("/persia.v1.PersiaService/{call}");
            for _ in 0..2 {
                let refused = raw(&mut channel, &path, body.clone()).await;
                assert_eq!(refused.code(), code, "{call}: {refused:?}");
            }
        }
    });
    let (entries_kb, beside_entries) =
        growth_beside_clients(&clients, &server, entries.collect(), context);

    println!(
        "crowd: {context}: the peak resident memory grew by {pages_kb} kB for {ASKING} clients that ask for pages of 32 \
         times the response limit, and by {entries_kb} kB more for {ASKING} that send 17 MiB of small entries; the \
         clients within the limits: alone {alone}; beside the pages {beside_pages}; beside the entries \
         {beside_entries}"
    );
    let asking = ASKING as u64;
    let page_ceiling = asking * (16 << 10) + GOOD_KB;
    assert!(
        pages_kb < page_ceiling,
        "{context}: {pages_kb} kB for the pages, over {page_ceiling} kB"
    );
    let entry_ceiling = asking * (2 * (REQUEST as u64 >> 10) + (8 << 10)) + GOOD_KB;
    assert!(
        entries_kb < entry_ceiling,
        "{context}: {entries_kb} kB for the entries, over {entry_ceiling} kB"
    );
    drop(clients);
    server.stop_cleanly(context);
}
