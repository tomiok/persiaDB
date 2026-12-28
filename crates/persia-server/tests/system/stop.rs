//! SIGTERM under load (SPEC §14): clients call in a loop when the signal comes, `Search` and `PutBlob` among their
//! calls (ROADMAP 13.0.6, 13.0.7). The server ends the calls in flight, refuses the rest, closes the database and
//! exits 0; what it answered is in the file, every blob of an answered `PutBlob` included.
//!
//! And SIGTERM under peers that never end (ROADMAP 13.0.20): the stop waits for them up to its bound, then closes
//! the database without them.
//!
//! And SIGTERM under a `Put` stream that its client keeps open (SPEC §12.2 "The stop"; ROADMAP 13.0.5): the server
//! answers the stream, which so does not hold the stop, and keeps what the stream put.

use std::io::{Read as _, Write as _};

use super::*;

/// The documents of each message of a `Put` stream, in the order sent.
type Stream = Vec<Vec<Place>>;

/// A small `Put` stream for `collection`: one to three messages, each of one or two documents with no fields,
/// under ids that no other stream of the client has.
fn small_stream(rng: &mut Rng, collection: &str, step: u64) -> Stream {
    let message = |rng: &mut Rng, message: u64| {
        let place = |document| {
            (
                collection.to_owned(),
                format!("s{step}m{message}d{document}"),
            )
        };
        (0..=rng.below(2)).map(place).collect()
    };
    (0..=rng.below(3))
        .map(|number| message(rng, number))
        .collect()
}

/// The messages of `stream`, as the call sends them.
fn messages(stream: &Stream) -> Vec<proto::PutRequest> {
    let message = |documents: &Vec<Place>| {
        let collection = documents.first().map_or("", |(collection, _)| collection);
        putting(
            collection,
            documents.iter().map(|(_, id)| bare(id)).collect(),
        )
    };
    stream.iter().map(message).collect()
}

/// How a client's loop ended.
#[derive(Debug)]
struct Ended {
    /// The names whose create was answered.
    created: Vec<String>,
    /// The create that was refused or lost, if the last call was one.
    in_doubt: Option<String>,
    /// The documents of the streams that were answered.
    put: Vec<Place>,
    /// The stream that was refused or lost, if the last call was one.
    stream: Option<Stream>,
    /// The blobs of the answered `PutBlob`s: each reference, with the bytes that were sent.
    blobs: Vec<(proto::BlobRef, Vec<u8>)>,
    /// How many `Search`es were answered, each with the documents of an answered stream.
    searches: usize,
    newest: u64,
    /// The call that failed, and its status.
    last: &'static str,
    status: Status,
}

/// The size of a blob of the stop scenario: nothing, one byte, the sizes around the 64 KiB up to which a writer
/// keeps a blob inside its manifest (SPEC §9.1.1), small ones, and one in eight above a megabyte, which is long
/// enough to write that the signal finds some of them in flight.
fn a_blob_size(rng: &mut Rng) -> usize {
    let below = |rng: &mut Rng, bound: u64| usize::try_from(rng.below(bound)).unwrap();
    match rng.below(8) {
        0 => below(rng, 2),
        1 => 65_535 + below(rng, 3),
        2 => 1_000_000 + below(rng, 500_000),
        _ => below(rng, 20_000),
    }
}

/// The steps of a client's loop, by the step's number modulo six.
const CREATE: u64 = 0;
const PUT: u64 = 1;
const SEARCH: u64 = 2;
const COMMIT: u64 = 3;
const PUT_BLOB: u64 = 4;

/// The `Search` step of a client: every document of one of its collections, at the newest `manifest_seq` it was
/// told. An answer is the ids of the stream that collection holds, and nothing else.
async fn search_step(
    client: &mut Client,
    (collection, ids): &(String, Vec<String>),
    newest: u64,
    me: u64,
) -> Result<u64, Status> {
    let found = client
        .search(searching(collection, EVERY_DOCUMENT, newest))
        .await?
        .into_inner();
    assert_eq!(
        hit_ids(&found.response_json),
        *ids,
        "client {me}: Search of {collection:?} did not find the documents of its answered stream"
    );
    Ok(found.manifest_seq)
}

/// The `PutBlob` step of a client: the answer's `manifest_seq`, and the reference it carries with the bytes sent.
async fn put_blob_step(
    client: &mut Client,
    data: Vec<u8>,
    context: &str,
) -> Result<(u64, (proto::BlobRef, Vec<u8>)), Status> {
    let answer = client.put_blob(blob_of(data.clone())).await?.into_inner();
    let seq = answer.manifest_seq;
    Ok((seq, (stored_reference(answer, &data, context), data)))
}

/// One client: a create, a small `Put` stream for the collection it just created, a `Search` of that collection or
/// of the one before it, a commit, a `PutBlob`, a listing, and again, until a call fails. The connection is closed
/// then, with the client: the stop waits for it.
///
/// Each collection is this client's own and holds the documents of one answered stream, so a `Search` that is
/// answered has one right answer, before the signal and after it (SPEC §14: a read is still served): the ids of that
/// stream. It searches the collection of this cycle, whose documents no call has committed yet, or the one of the
/// cycle before, which a `Commit` followed.
async fn client(addr: SocketAddr, me: u64, mut rng: Rng, answers: Arc<AtomicUsize>) -> Ended {
    let mut client = connect(addr).await.unwrap();
    let (mut created, mut put, mut blobs) = (Vec::new(), Vec::new(), Vec::new());
    // The collections that hold a stream, in the order created, each with the sorted ids of its documents.
    let mut holding: Vec<(String, Vec<String>)> = Vec::new();
    let (mut newest, mut searches) = (0, 0);
    let mut n = 0_u64;
    loop {
        let step = n % 6;
        let name = format!("c{me}n{n}");
        // The step after a create: a stream for the collection of that create, which was answered.
        let stream = (step == PUT).then(|| small_stream(&mut rng, &format!("c{me}n{}", n - 1), n));
        let blob = (step == PUT_BLOB).then(|| {
            let size = a_blob_size(&mut rng);
            drawn_bytes(&mut rng, size)
        });
        let (answer, last) = match step {
            CREATE => (
                client
                    .create_collection(named(&name))
                    .await
                    .map(|created| created.into_inner().manifest_seq),
                "CreateCollection",
            ),
            PUT => {
                let sent = support::sent(messages(stream.as_ref().unwrap()));
                let answer = client.put(sent).await;
                (answer.map(|put| put.into_inner().manifest_seq), "Put")
            }
            SEARCH => {
                let back = usize::try_from(rng.below(2)).unwrap();
                let held = holding.iter().rev().nth(back).or(holding.last()).unwrap();
                (search_step(&mut client, held, newest, me).await, "Search")
            }
            COMMIT => (
                client
                    .commit(proto::CommitRequest {})
                    .await
                    .map(|committed| committed.into_inner().manifest_seq),
                "Commit",
            ),
            PUT_BLOB => {
                let context = format!("client {me}, step {n}");
                let answer = put_blob_step(&mut client, blob.unwrap(), &context).await;
                let answer = answer.map(|(seq, stored)| {
                    blobs.push(stored);
                    seq
                });
                (answer, "PutBlob")
            }
            _ => (
                client
                    .list_collections(listing(newest))
                    .await
                    .map(|listed| listed.into_inner().manifest_seq),
                "ListCollections",
            ),
        };
        let seq = match answer {
            Ok(seq) => seq,
            Err(status) => {
                return Ended {
                    created,
                    in_doubt: (step == CREATE).then_some(name),
                    put,
                    stream,
                    blobs,
                    searches,
                    newest,
                    last,
                    status,
                };
            }
        };
        assert!(
            seq >= newest,
            "client {me}: manifest_seq went back from {newest} to {seq}"
        );
        newest = seq;
        match step {
            CREATE => created.push(name),
            SEARCH => searches += 1,
            _ => {}
        }
        if let Some(stream) = stream {
            let documents: Vec<Place> = stream.into_iter().flatten().collect();
            let mut ids: Vec<String> = documents.iter().map(|(_, id)| id.clone()).collect();
            ids.sort_unstable();
            if let Some((collection, _)) = documents.first() {
                holding.push((collection.clone(), ids));
            }
            put.extend(documents);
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
    /// The documents of the streams that were answered, and of the messages that a refused stream's count covers.
    documents: BTreeSet<Place>,
    /// How many of them a count covers, and how many documents of refused or lost streams no count covers: those
    /// are in doubt, and not judged.
    counted: usize,
    documents_in_doubt: usize,
    /// The blobs of the answered `PutBlob`s, each reference with the bytes that were sent, and how many `Search`es
    /// were answered with the documents of an answered stream.
    blobs: Vec<(proto::BlobRef, Vec<u8>)>,
    searches: usize,
    newest: u64,
    /// How each client's last call ended, for the report: the call, then its status.
    endings: Vec<String>,
}

impl Told {
    /// Adds one client's ending. The service refuses a call during a stop only because it is stopping
    /// (`UNAVAILABLE` as `PERSIA_CLOSED`, with `persia-put-count` on a `Put`: a write that reached it once the stop
    /// began, any call once the database is closing; SPEC §14); any other failure of its own fails the test. A
    /// failure the transport made carries nothing of the server's (SPEC §12.2 "Errors"). The rule is one for every
    /// call of the loop: for a `PutBlob`, whose requests here have no fault of their own, and for a `Search`, which
    /// the stop serves until the database closes. A `PutBlob` that was refused or lost is in doubt, and not judged.
    fn add(&mut self, ended: Ended, context: &str) {
        let (status, last) = (&ended.status, ended.last);
        let context = &format!("{context}: {last}");
        if answered(status) {
            assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
            assert_eq!(
                error_code(status),
                Some("PERSIA_CLOSED"),
                "{context}: {status:?}"
            );
            self.endings.push(format!("{last}: PERSIA_CLOSED"));
        } else {
            assert_eq!(error_code(status), None, "{context}: {status:?}");
            let ending = format!(
                "{last}: transport {:?} ({})",
                status.code(),
                status.message()
            );
            self.endings.push(ending);
        }
        if let Some(stream) = ended.stream {
            self.add_stream(stream, status, context);
        }
        self.acknowledged.extend(ended.created);
        self.in_doubt.extend(ended.in_doubt);
        self.documents.extend(ended.put);
        self.blobs.extend(ended.blobs);
        self.searches += ended.searches;
        self.newest = self.newest.max(ended.newest);
    }

    /// Adds the stream that ended a client's loop. Every `Put` status the service made carries the count (SPEC
    /// §12.2 "The count"): that many documents, the first of the stream, were put, and they are the documents of
    /// whole messages. The rest of the stream is in doubt, and so is all of a stream whose status the transport
    /// made: without the key nothing is known.
    fn add_stream(&mut self, stream: Stream, status: &Status, context: &str) {
        let mut counted = 0;
        if answered(status) {
            let count = put_count(status).unwrap_or_else(|| {
                panic!("{context}: a Put status of the service without {PUT_COUNT}: {status:?}")
            });
            let count: usize = count.parse().unwrap();
            let mut documents = 0;
            for message in &stream {
                if documents + message.len() > count {
                    break;
                }
                documents += message.len();
                counted += 1;
            }
            assert_eq!(
                documents, count,
                "{context}: {PUT_COUNT} is {count}, which is no whole number of the stream's messages: {stream:?}"
            );
            let ending = format!("Put: PERSIA_CLOSED, {PUT_COUNT} {count}");
            if let Some(last) = self.endings.last_mut() {
                *last = ending;
            }
        }
        for (number, message) in stream.into_iter().enumerate() {
            if number < counted {
                self.counted += message.len();
                self.documents.extend(message);
            } else {
                self.documents_in_doubt += message.len();
            }
        }
    }

    /// The file after the exit: the lock is released, and the final commit holds every answered create, every
    /// document that was acknowledged or counted, and no collection nobody asked for; and the file holds every blob
    /// of an answered `PutBlob`, whole. Returns how many creates that were not answered are there all the same.
    fn assert_kept(&self, path: &Path, context: &str) -> usize {
        verify(path, context);
        let db = Db::open(path).unwrap_or_else(|err| panic!("{context}: {err}"));
        let names: BTreeSet<String> = db.collection_names().unwrap().into_iter().collect();
        assert!(db.committed_seq().unwrap() >= self.newest, "{context}");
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
        for (collection, id) in &self.documents {
            let found = db.collection(collection).unwrap().get_json(id).unwrap();
            assert_eq!(
                found,
                Some(bare(id)),
                "{context}: lost the document {id:?} of {collection:?}, which a Put answered or counted"
            );
        }
        for (reference, data) in &self.blobs {
            let read = blob_in(&db, reference).unwrap_or_else(|err| {
                panic!("{context}: lost the blob {reference:?}, which a PutBlob answered: {err}")
            });
            // Not `assert_eq!`: a failure would print both blobs.
            assert!(
                read == *data,
                "{context}: the blob {reference:?} in the file is not the bytes that were put"
            );
        }
        db.close().unwrap();
        names.difference(&self.acknowledged).count()
    }

    /// The restart: a server over the file that the stop left serves every blob of an answered `PutBlob`, whole,
    /// through `GetBlob` (SPEC §12.2 "Durable when it answers"), and finds the documents that were acknowledged or
    /// counted with a `Search` of every document of each collection that holds some. Then it stops cleanly.
    fn assert_served_again(&self, path: &Path, context: &str) {
        let server = Server::start(path, context);
        {
            let runtime = support::Runtime::new();
            let mut client = reading_blobs(runtime.client(server.addr));
            for (reference, data) in &self.blobs {
                let read = get_blob(&runtime, &mut client, reference).unwrap_or_else(|status| {
                    panic!("{context}: lost the blob {reference:?}, which a PutBlob answered: {status:?}")
                });
                assert!(
                    read == *data,
                    "{context}: GetBlob of {reference:?} after the restart is not the bytes that were put"
                );
            }
            let mut held: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for (collection, id) in &self.documents {
                held.entry(collection).or_default().push(id);
            }
            for (collection, ids) in held {
                let response = search(&runtime, &mut client, collection, EVERY_DOCUMENT)
                    .unwrap_or_else(|status| {
                        panic!("{context}: Search of {collection:?}: {status:?}")
                    });
                let found = hit_ids(&response);
                // A collection holds one stream, and what a count does not cover of it is in doubt: every
                // document that was answered or counted is found, and the search may find the rest of the stream.
                for id in ids {
                    assert!(
                        found.iter().any(|found| found == id),
                        "{context}: Search of {collection:?} lost {id:?}, which a Put answered or counted"
                    );
                }
            }
        }
        server.stop_cleanly(context);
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
            .map(|me| {
                // Each client draws the shape of its streams from a generator of its own.
                let rng = Rng::new(seed, (0x570F_C11E << 32) | (round << 8) | me);
                runtime.spawn(client(server.addr, me, rng, Arc::clone(&answers)))
            })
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
        told.assert_served_again(&path, &context);
        let applied = told.assert_kept(&path, &context);
        let bytes: usize = told.blobs.iter().map(|(_, data)| data.len()).sum();
        println!(
            "stop: {context}: exit 0 in {took:?} after {} answers, {} creates answered, {} in doubt \
             ({applied} applied), {} documents answered or counted ({} counted), {} in doubt, {} Searches \
             answered, {} PutBlobs answered ({bytes} bytes), endings {:?}",
            answers.load(Ordering::SeqCst),
            told.acknowledged.len(),
            told.in_doubt.len(),
            told.documents.len(),
            told.counted,
            told.documents_in_doubt,
            told.searches,
            told.blobs.len(),
            told.endings,
        );
    }
}

/// SPEC §12.2 "The stop" and §14, on the binary: a `Put` stream that is open when SIGTERM comes, its client
/// neither sending nor ending it, is answered by the stop, so it does not hold the stop to its bound, and what it
/// put is in the final commit.
///
/// Connection A sends one message of two documents and keeps its stream open. A stream acknowledges no message
/// alone, so connection B reads until the second document is there, and closes. Then the signal. No time is
/// asserted: that the stream did not hold the stop is the warning the server logs only when the bound cut the wait,
/// which is absent. The stream is small and idle, so the service's answer is the expected one, `PERSIA_CLOSED` with
/// the count of both documents; a status the transport made in its place is told apart and carries nothing of the
/// service's, and the test prints which it read.
///
/// The close's commit is shown by the seq: no call committed the two documents, so a read-only open finds a commit
/// above the create's, whichever commit holds them (the close's, unless the idle flush's 10 seconds passed
/// first), and no older than any seq a response carried. That a document reads back shows no commit: an open
/// replays the log.
#[test]
fn a_put_stream_open_at_the_stop_is_answered_and_what_it_put_is_kept() {
    let context = "an open stream";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, context);
    let addr = server.addr;

    // Connection B, on a runtime that runs only inside its calls: it is closed before the signal.
    let reader = support::Runtime::new();
    let mut b = reader.client(addr);
    let created = reader
        .within(LIMIT, b.create_collection(named("kept")))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"))
        .into_inner()
        .manifest_seq;

    // Connection A, on threads of its own: it answers the server's shutdown while this thread waits for the exit.
    let clients = clients_runtime();
    let (sender, stream) = support::fed();
    let call = clients.spawn(async move {
        let mut a = connect(addr).await.unwrap();
        a.put(stream).await
    });
    sender
        .send(putting("kept", vec![bare("first"), bare("second")]))
        .unwrap();
    wait_for_the_document(&reader, &mut b, "kept", "second", context);
    let last = reader
        .within(LIMIT, b.get(getting("kept", "first")))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"))
        .into_inner();
    assert_eq!(last.document_json, Some(bare("first")), "{context}");
    drop(b);
    drop(reader);

    server.stop_cleanly(context);
    // The sender is still kept: the client never ended its stream.
    let status = clients
        .block_on(async { tokio::time::timeout(LIMIT, call).await })
        .unwrap_or_else(|_| panic!("{context}: the stream did not end with the server"))
        .unwrap()
        .expect_err("a stream that its client never ended was answered with a response");
    let ending = assert_ended_by_the_stop(&status, "2", context);
    drop(sender);

    verify(&path, context);
    let found = on_disk(&path);
    let committed = found.committed_seq().unwrap();
    assert!(
        committed > created,
        "{context}: no commit holds the stream's documents: {created} -> {committed}"
    );
    assert!(
        committed >= last.manifest_seq,
        "{context}: a response named the commit {}, and the file is at {committed}",
        last.manifest_seq
    );
    drop(found);
    let db = Db::open(&path).unwrap_or_else(|err| panic!("{context}: {err}"));
    let kept = db.collection("kept").unwrap();
    for id in ["first", "second"] {
        assert_eq!(kept.get_json(id).unwrap(), Some(bare(id)), "{context}");
    }
    db.close().unwrap();
    println!(
        "stop: {context}: exit 0 with no warning; the stream ended with {ending} ({:?}: {}); commits {created} -> \
         {committed}",
        status.code(),
        status.message()
    );
}

/// HTTP/2's client preface (RFC 9113 §3.4), and the frame types and the flag the raw peers use (§6).
pub(super) const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
pub(super) const HEADERS: u8 = 1;
pub(super) const RST_STREAM: u8 = 3;
pub(super) const SETTINGS: u8 = 4;
pub(super) const PING: u8 = 6;
pub(super) const GOAWAY: u8 = 7;
/// `ACK` on SETTINGS and PING.
pub(super) const ACK: u8 = 0x1;
/// `END_HEADERS` on HEADERS, without `END_STREAM`: the request's body is still to come.
pub(super) const END_HEADERS: u8 = 0x4;

/// One HTTP/2 frame: its 9-byte header (length, type, flags, stream), then the payload.
pub(super) fn frame(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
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

/// A raw connection that the server has accepted, and that has sent the HTTP/2 preface: the transport reads before
/// it writes, to tell HTTP/1 from HTTP/2 (SPEC §12.2 "Health"), and answers the preface with its settings frame,
/// which is read here. A connection still in the listen backlog would be reset by the stop and hold nothing. The
/// frame is read whole, so what the peer reads next starts at a frame.
fn accepted(addr: SocketAddr, context: &str) -> std::net::TcpStream {
    let mut peer = std::net::TcpStream::connect(addr).unwrap();
    peer.set_read_timeout(Some(LIMIT)).unwrap();
    peer.write_all(PREFACE).unwrap();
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

    // The first peer sends nothing, so the server sends it nothing: that it was accepted follows from the peers
    // after it, which the listener takes in the order of their connects. It does not hold the stop: the transport
    // drops a connection that has not spoken when it is told to stop. The other three hold it.
    let silent = std::net::TcpStream::connect(server.addr).unwrap();
    silent.set_read_timeout(Some(LIMIT)).unwrap();
    let preface_only = accepted(server.addr, "the peer that sends the preface");
    let handshake = |peer: &mut std::net::TcpStream| {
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
