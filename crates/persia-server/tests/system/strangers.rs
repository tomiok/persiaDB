//! Peers with no credentials beside clients that have them, on the binary (SPEC §12.2 "Load", §12.3 "What
//! authentication bounds", §14; ROADMAP 13.0.52, 13.0.53, 13.0.54; ADR-0080 items 12 and 13), where the bounds of
//! part 41 meet each other and the ones before them:
//!
//! - which connection goes when the peers have several addresses (127.0.0.0/8 is the loopback's on Linux, so a peer
//!   of a test chooses its own);
//! - peers that connect without a pause beside clients that connect, call once and leave, with the server's
//!   descriptors, threads and memory counted;
//! - a first call that races the replacement of its own connection;
//! - a `Put` stream and a download that are open while every other place changes hands, up to a kill and a stop;
//! - slowed refusals: every stream of a connection at once, streams given up while they wait, messages that come
//!   after the refusal, and a stop.
//!
//! `security` has the plain cases: a client beside eight peers, and one peer that is slowed.

use std::collections::VecDeque;
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::sync::atomic::AtomicBool;

use support::tls;
use support::{RESERVE_LIFETIME, TEST_KEY, UNKNOWN_TEST_KEY, with_key};
use tonic::transport::Channel;

use super::in_flight::started_with;
use super::load::{ATTEMPTS, assert_refused_for_the_reserve, descriptors, health_over_http2};
use super::peer::{Peer, get_blob_request, prefixed, put_request};
use super::security::{
    Asked, REFUSED_AT_ONCE, assert_clean_stop, assert_no_secret_in, assert_unauthenticated,
    bounded, key_file, read_to_its_end, secured,
};
use super::stop::{PREFACE, SETTINGS, frame};
use super::*;

/// How long a refusal waits on a connection that keeps failing (SPEC §12.3).
const REFUSAL_WAIT: Duration = Duration::from_secs(1);

/// The loopback address `127.0.0.<n>`.
fn address(n: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(127, 0, 0, n))
}

/// A socket connected to `server` from `from`, with the read limit of a raw peer.
fn socket_from(runtime: &support::Runtime, from: IpAddr, server: SocketAddr) -> TcpStream {
    let socket = runtime.block_on(async {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(SocketAddr::new(from, 0)).unwrap();
        socket.connect(server).await.unwrap()
    });
    let socket = socket.into_std().unwrap();
    socket.set_nonblocking(false).unwrap();
    socket.set_read_timeout(Some(LIMIT)).unwrap();
    socket
}

/// A server in cleartext that asks for the TEST key, with the flags `more`.
fn keyed(path: &Path, more: &[&str], context: &str) -> Server {
    let keys = key_file(path.parent().unwrap());
    let mut flags = vec!["--api-keys-file", keys.to_str().unwrap()];
    flags.extend(more);
    started_with(path, &flags, context)
}

/// Starts `Stats` with `key` on `peer`: its headers, and its message in a frame that ends the stream.
fn stats_with(peer: &mut Peer, key: &str) -> u32 {
    let stream = peer.open_with(
        "Stats",
        None,
        &[("authorization", &format!("Bearer {key}"))],
    );
    peer.send(stream, &prefixed(&[]), true);
    stream
}

/// `Stats` with the TEST key on `peer`, which must be served.
#[track_caller]
fn served(peer: &mut Peer, context: &str) {
    let stream = stats_with(peer, TEST_KEY);
    let status = peer.answer(stream).status(context);
    assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
}

/// The calls a connection may have refused before it is slowed, refused on `peer`: the next one waits.
fn until_slowed(peer: &mut Peer, context: &str) {
    for _ in 0..REFUSED_AT_ONCE {
        let stream = stats_with(peer, UNKNOWN_TEST_KEY);
        assert_unauthenticated(&peer.answer(stream).status(context), context);
    }
}

/// A number of `/proc/<pid>/status`: `Threads`, or `VmRSS` in kB.
fn of_the_process(pid: u32, name: &str) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix(name));
    let value = line.unwrap().trim_start_matches(':').trim();
    value.trim_end_matches("kB").trim().parse().unwrap()
}

/// SPEC §12.3 "What authentication bounds": "of the address that has the most such connections, the oldest; of two
/// addresses that have as many, the one whose oldest connection is older", on the binary with `--max-connections 4`
/// and peers on six loopback addresses, one connect after another. After each, the connection that had to go reads
/// its end and every other one of the four still answers a PING, which a connection that is ending does not. A
/// connection whose peer made one call with the key stays, whatever its address holds and however old it is.
#[test]
fn the_connection_that_goes_is_the_oldest_of_the_address_that_holds_the_most() {
    let context = "the choice between addresses at --max-connections 4";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = keyed(&path, &["--max-connections", "4"], context);
    let runtime = support::Runtime::new();

    // Each peer by its name: its address, a dot, and which of that address's it is.
    let mut open: Vec<(&str, Peer)> = Vec::new();
    // Who connects, and who goes for it.
    let steps = [
        ("3.a", None),
        ("2.a", None),
        ("2.b", None),
        ("2.c", None),
        // .2 has three and .3 the oldest of all: the oldest of .2.
        ("4.a", Some("2.a")),
        // .2 has two, .3 and .4 one each.
        ("4.b", Some("2.b")),
        // .4 has two now, and its connections are the newest of all.
        ("5.a", Some("4.a")),
        // One each: the oldest of all.
        ("6.a", Some("3.a")),
        // One each: 2.c, 4.b, 5.a, 6.a, and 2.c is the oldest, but its peer has called with the key.
        ("7.a", Some("4.b")),
        ("7.b", Some("5.a")),
        // .7 has two.
        ("2.d", Some("7.a")),
        // One each: 6.a, 7.b, 2.d. The proven connection of .2 does not count as one of its address.
        ("2.e", Some("6.a")),
        ("6.b", Some("2.d")),
    ];
    for (name, goes) in steps {
        let context = format!("{context}: {name} connects");
        if name == "7.a" {
            let (_, first) = open.iter_mut().find(|(name, _)| *name == "2.c").unwrap();
            served(first, &context);
        }
        let from = address(name.split_once('.').unwrap().0.parse().unwrap());
        let socket = socket_from(&runtime, from, server.addr);
        let mut peer = Peer::over(socket, &context);
        // The server has accepted it, and made its place, once it answers.
        peer.round_trip();
        open.push((name, peer));
        if let Some(goes) = goes {
            let at = open.iter().position(|(name, _)| *name == goes).unwrap();
            let (_, mut gone) = open.remove(at);
            let _ = gone.until_closed();
        }
        assert!(open.len() <= 4, "{context}");
        for (_, peer) in &mut open {
            peer.round_trip();
        }
    }
    let (_, mut first) = open.remove(0);
    served(&mut first, context);
    drop((first, open));
    server.stop_cleanly(context);
}

/// The open descriptors of the process `pid` once their count stays the same: the connections that were ending have.
fn settled(pid: u32, context: &str) -> usize {
    let began = Instant::now();
    let mut count = descriptors(pid);
    loop {
        std::thread::sleep(Duration::from_millis(20));
        let next = descriptors(pid);
        if next == count {
            return count;
        }
        count = next;
        assert!(
            began.elapsed() < LIMIT,
            "{context}: the descriptors never settled"
        );
    }
}

/// The second of two samples of a server's resident memory, in kB, is at most `margin` over the first.
#[track_caller]
fn assert_memory_is_held(resident: &[u64], margin: u64, context: &str) {
    let &[first, last] = resident else {
        panic!("{context}: not two samples: {resident:?}");
    };
    assert!(
        last < first + margin,
        "{context}: resident memory went from {first} to {last} kB"
    );
}

/// The documents of `notes` in the file at `path` are those of `ids` and no other.
fn assert_holds_exactly(path: &Path, ids: &BTreeSet<String>, context: &str) {
    verify(path, context);
    let db = on_disk(path);
    let notes = db.collection("notes").unwrap();
    let held = notes.search_json_text(EVERY_DOCUMENT).unwrap();
    let held: BTreeSet<String> = hit_ids(&held).into_iter().collect();
    assert!(held.len() < 10_000, "{context}: more than one page");
    let lost: Vec<&String> = ids.difference(&held).collect();
    let added: Vec<&String> = held.difference(ids).collect();
    assert!(
        lost.is_empty() && added.is_empty(),
        "{context}: the file lacks {lost:?}, which were answered, and holds {added:?}, which were not"
    );
}

/// What the peers of a flood send and then hold, each peer one of these: nothing, a part of what opens a connection,
/// or all of it, which leaves the server waiting: for the rest of a handshake over TLS, for a request in cleartext.
fn held_by_strangers(tls: bool) -> Vec<Vec<u8>> {
    let whole = if tls {
        tls::Peer::default().hello()
    } else {
        [PREFACE, &frame(SETTINGS, 0, 0, &[])].concat()
    };
    vec![Vec::new(), whole.split_at(10).0.to_vec(), whole]
}

/// How many connections each thread of a flood holds.
const HELD: usize = 16;

/// One thread of a flood, from 127.0.0.1: it connects as fast as the server accepts, writes one of `kinds`, by the
/// draw, and holds its last [`HELD`] connections. Before it connects again it reads the end of its oldest one, which
/// the server makes for a newer connection: so the listen queue never overflows, where a connect waits a second for
/// its next attempt and the test would measure that. After one such end in eight, by the draw, all its other peers leave
/// by themselves at once: the server then has places free that a moment before were the flood's, and must not end a
/// client for want of one (it did, in one run in five of an earlier form of this test, by a table it read after the
/// gate). It goes on until `done`, or until the server does not accept.
fn flooding(
    addr: SocketAddr,
    kinds: &[Vec<u8>],
    mut rng: Rng,
    done: &AtomicBool,
    made: &AtomicUsize,
) {
    let mut held: VecDeque<TcpStream> = VecDeque::new();
    while !done.load(Ordering::SeqCst) {
        if held.len() == HELD {
            let oldest = held.front_mut().unwrap();
            // A short read limit, to see `done`; and what the server says before the end is read over.
            match oldest.read(&mut [0; 4096]) {
                Ok(1..) => continue,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => continue,
                Ok(0) | Err(_) => drop(held.pop_front()),
            }
            if rng.below(8) == 0 {
                held.clear();
            }
        }
        let Ok(mut peer) = TcpStream::connect(addr) else {
            break;
        };
        peer.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        // The server may have ended it already: that is what it is for.
        let kind = usize::try_from(rng.below(kinds.len() as u64)).unwrap();
        let _ = peer.write_all(kinds.get(kind).unwrap());
        held.push_back(peer);
        made.fetch_add(1, Ordering::SeqCst);
    }
}

/// A new connection to `addr` from `from`, with what `asked` asks of a handshake, or in cleartext.
async fn channel_from(
    addr: SocketAddr,
    from: IpAddr,
    asked: Option<Asked>,
) -> Result<Channel, tonic::transport::Error> {
    let endpoint = match asked {
        Some(asked) => tls::endpoint(addr, asked.identity())?,
        None => Endpoint::from_shared(format!("http://{addr}")).unwrap(),
    };
    endpoint.local_address(Some(from)).connect().await
}

/// What the clients of a flooded server were answered.
#[derive(Debug, Default)]
struct UnderFlood {
    served: usize,
    /// Refused because the place of the connection that was ended for theirs did not come free in 100 ms, so they
    /// were of the reserve (SPEC §12.3): on a loaded machine only.
    of_the_reserve: usize,
    slowest: Duration,
}

/// One client that connects from an address of its own, puts one document and leaves, `rounds` times over. A
/// connection of the reserve is refused and made again; any other failure is the test's.
async fn comes_and_goes(
    addr: SocketAddr,
    me: u8,
    asked: Option<Asked>,
    rounds: usize,
    context: String,
) -> UnderFlood {
    let mut told = UnderFlood::default();
    while told.served < rounds {
        let context = format!("{context}: the client {me}, call {}", told.served);
        let began = Instant::now();
        let put = async {
            let channel = channel_from(addr, address(me), asked)
                .await
                .map_err(|err| Status::unknown(format!("its connection failed: {err:?}")))?;
            let id = format!("c{me}n{}", told.served);
            let message = support::sent(vec![putting("notes", vec![bare(&id)])]);
            Client::new(channel).put(with_key(message, TEST_KEY)).await
        };
        match put.await {
            Ok(_) => {
                told.served += 1;
                told.slowest = told.slowest.max(began.elapsed());
            }
            Err(status) if answered(&status) => {
                assert_refused_for_the_reserve(&status, &context);
                told.of_the_reserve += 1;
            }
            // The reserve's second passed before the answer was read: a machine that stalled.
            Err(_) if began.elapsed() >= RESERVE_LIFETIME => told.of_the_reserve += 1,
            Err(status) => panic!("{context}: {:?} in: {status:?}", began.elapsed()),
        }
    }
    told
}

/// SPEC §12.3 "What authentication bounds": "peers with no credentials keep out no client of another address, however
/// many connections they open", under peers that never stop connecting, in cleartext and with TLS and client certificates.
///
/// `--max-connections 16`. Three threads on 127.0.0.1 connect as fast as the server accepts, each holding its last
/// sixteen connections: silent ones, ones in the middle of their handshake or of the preface, and ones that sent
/// all of it. Three clients, each on an address of its own, connect, put one document and leave, over and over, and
/// each is served, at its first attempt unless the machine stalls. A connection of theirs is never the one to go:
/// the flood's address has more. The server never holds more than the limit and the reserve (`/proc/<pid>/fd`, sampled); once the flood has ended it
/// has the descriptors and the threads it began with; and its memory after the second half of the flood is what it
/// was after the first, within 16 MiB (measured: 0.1 to 1.4 MiB more).
#[test]
fn clients_that_come_and_go_are_served_beside_peers_that_never_stop_connecting() {
    const LIMIT_OF_CONNECTIONS: usize = 16;
    const RESERVE: usize = 8;
    const ROUNDS: usize = 40;
    let seed = seed();
    for asked in [None, Some(Asked::Both)] {
        let context = format!("a flood of peers without credentials ({asked:?}), seed {seed}");
        let context = context.as_str();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let limit = LIMIT_OF_CONNECTIONS.to_string();
        let flags = ["--max-connections", limit.as_str()];
        let server = match asked {
            Some(asked) => secured(&path, asked, &flags, context),
            None => keyed(&path, &flags, context),
        };
        let (addr, pid) = (server.addr, server.process.child.id());
        let runtime = clients_runtime();
        bounded(
            &runtime,
            async {
                let mut client = Client::new(channel_from(addr, address(2), asked).await.unwrap());
                let create = with_key(named("notes"), TEST_KEY);
                client.create_collection(create).await.unwrap();
            },
            context,
        );
        let idle = settled(pid, context);
        let threads = of_the_process(pid, "Threads");
        let ceiling = idle + LIMIT_OF_CONNECTIONS + RESERVE;

        let kinds = held_by_strangers(asked.is_some());
        let made = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let done = AtomicBool::new(false);
        let mut told = Vec::new();
        let mut resident = Vec::new();
        std::thread::scope(|scope| {
            for thread in 0..3 {
                let rng = Rng::new(seed, 0x5353_0000 | thread);
                let (kinds, done, made) = (&kinds, &done, &made);
                scope.spawn(move || flooding(addr, kinds, rng, done, made));
            }
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    most.fetch_max(descriptors(pid), Ordering::SeqCst);
                    std::thread::sleep(Duration::from_micros(500));
                }
            });
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for _half in 0..2 {
                    let target = made.load(Ordering::SeqCst) + 1_000;
                    let clients = (2..5).map(|me| {
                        let context = context.to_owned();
                        runtime.spawn(comes_and_goes(addr, me, asked, ROUNDS, context))
                    });
                    for client in clients.collect::<Vec<_>>() {
                        told.push(bounded(&runtime, client, context).unwrap());
                    }
                    let began = Instant::now();
                    while made.load(Ordering::SeqCst) < target {
                        assert!(began.elapsed() < LIMIT, "{context}: the flood stalled");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    resident.push(of_the_process(pid, "VmRSS"));
                }
            }));
            // The threads end also when a client failed: the scope joins them.
            done.store(true, Ordering::SeqCst);
            if let Err(panic) = run {
                std::panic::resume_unwind(panic);
            }
        });

        let (made, most) = (made.into_inner(), most.into_inner());
        println!(
            "strangers: {context}: {made} connections of the flood; the clients: {told:?}; at most {most} \
             descriptors ({idle} idle, ceiling {ceiling}); resident after each half: {resident:?} kB"
        );
        assert!(
            most <= ceiling,
            "{context}: {most} descriptors, over the ceiling {ceiling}"
        );
        let began = Instant::now();
        while descriptors(pid) > idle || of_the_process(pid, "Threads") > threads {
            assert!(
                began.elapsed() < LIMIT,
                "{context}: after the flood {} descriptors ({idle} before) and {} threads ({threads} before)",
                descriptors(pid),
                of_the_process(pid, "Threads")
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_memory_is_held(&resident, 16 * 1024, context);
        drop(runtime);
        let (exit, log) = server.stop();
        assert_clean_stop(exit, &log, context);
        assert_no_secret_in(&log, context);
        let put = (2..5).flat_map(|me| (0..ROUNDS).map(move |n| format!("c{me}n{n}")));
        assert_holds_exactly(&path, &put.collect(), context);
    }
}

/// How the first calls of the racing clients ended.
#[derive(Debug, Default)]
struct Raced {
    /// The ids of the documents whose `Put` was answered.
    answered: BTreeSet<String>,
    /// Refused by the service, `PERSIA_TRANSIENT`: the connection was ended a moment before, or is of the reserve.
    refused: usize,
    /// Connections that ended under the call, or before it.
    ended: usize,
}

/// SPEC §12.3 (ADR-0080 item 12): "A connection has authenticated once one of its calls has been admitted [...] From
/// then on it is never ended for another", and "a call on a connection that was ended a moment before is refused, so
/// no write starts there". So the first `Put` of a connection is applied when it is answered and not otherwise,
/// whichever of the two came first at the server: a client that reads the end of its connection may send it again.
///
/// `--max-connections 2` and eight clients on one address, each connecting, putting one document with the key and
/// leaving, eighty times over and until one was answered, with a drawn pause of up to 300 µs between its connect and its call: every connect
/// of one is the end of another that has not called yet. An answered connection answers a second call. At the end
/// the server, and the file after a `kill -9` that follows one `Commit`, hold exactly the documents answered.
#[test]
fn a_first_call_that_races_the_end_of_its_connection_is_applied_only_if_it_is_answered() {
    const CLIENTS: u64 = 8;
    const ROUNDS: u64 = 80;
    let seed = seed();
    let context = format!("first calls at --max-connections 2, seed {seed}");
    let context = context.as_str();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = keyed(&path, &["--max-connections", "2"], context);
    let addr = server.addr;
    let runtime = clients_runtime();
    let create = async {
        let mut client = connect(addr).await.unwrap();
        let create = with_key(named("notes"), TEST_KEY);
        client.create_collection(create).await.unwrap();
    };
    bounded(&runtime, create, context);

    let racing = |me: u64| {
        let context = format!("{context}: the client {me}");
        let mut rng = Rng::new(seed, 0x5354_0000 | me);
        async move {
            let mut told = Raced::default();
            // And on until one was answered: the last client to go on has nobody to race.
            for n in 0.. {
                if n >= ROUNDS && !told.answered.is_empty() {
                    break;
                }
                let began = Instant::now();
                let Ok(mut client) = connect(addr).await else {
                    told.ended += 1;
                    continue;
                };
                let pause = Duration::from_micros(rng.below(300));
                let since = Instant::now();
                while since.elapsed() < pause {
                    tokio::task::yield_now().await;
                }
                let id = format!("c{me}n{n}");
                let message = support::sent(vec![putting("notes", vec![bare(&id)])]);
                match client.put(with_key(message, TEST_KEY)).await {
                    Ok(_) => {
                        told.answered.insert(id);
                        let again = client
                            .stats(with_key(proto::StatsRequest {}, TEST_KEY))
                            .await;
                        if let Err(status) = again {
                            panic!("{context}: the call after an answered one: {status:?}");
                        }
                    }
                    Err(status) if answered(&status) => {
                        assert_refused_for_the_reserve(&status, &context);
                        told.refused += 1;
                    }
                    Err(status) => {
                        assert_eq!(error_code(&status), None, "{context}: {status:?}");
                        assert!(began.elapsed() < LIMIT, "{context}: {status:?}");
                        told.ended += 1;
                    }
                }
            }
            told
        }
    };
    let clients: Vec<_> = (0..CLIENTS).map(|me| runtime.spawn(racing(me))).collect();
    let mut told = Raced::default();
    for client in clients {
        let one = bounded(&runtime, client, context).unwrap();
        told.answered.extend(one.answered);
        told.refused += one.refused;
        told.ended += one.ended;
    }
    println!(
        "strangers: {context}: {} first calls answered, {} refused by the service, {} connections ended",
        told.answered.len(),
        told.refused,
        told.ended
    );
    assert!(
        !told.answered.is_empty() && told.ended > 0,
        "{context}: nothing raced: {told:?}"
    );

    // Every client has gone, so the next one has a place.
    let commit = async {
        let began = Instant::now();
        loop {
            let mut client = connect(addr).await.unwrap();
            let commit = with_key(proto::CommitRequest {}, TEST_KEY);
            match client.commit(commit).await {
                Ok(_) => break,
                Err(status) => assert_refused_for_the_reserve(&status, context),
            }
            assert!(began.elapsed() < LIMIT, "{context}: no place came free");
        }
    };
    bounded(&runtime, commit, context);
    drop(runtime);
    server.kill();
    assert_holds_exactly(&path, &told.answered, context);
}

/// Creates `notes` and stores the blob `data`, on a connection that then ends: the blob's reference.
fn a_collection_and_a_blob(addr: SocketAddr, data: &[u8], context: &str) -> proto::BlobRef {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(addr);
    let create = client.create_collection(with_key(named("notes"), TEST_KEY));
    runtime.within(LIMIT, create).unwrap();
    let put = client.put_blob(with_key(blob_of(data.to_vec()), TEST_KEY));
    let stored = runtime.within(LIMIT, put).unwrap();
    stored_reference(stored.into_inner(), data, context)
}

/// SPEC §12.3: a connection that has authenticated "is never ended for another, for as long as it lives", whatever
/// it is doing: one with a `Put` stream open that sends now and then, and one with a download whose peer reads
/// nothing. `--max-connections 4`: the two hold two places, and 400 peers with no credentials pass through the other
/// two. The stream takes a message after every forty of them and the connection of the stream answers other `Put`s;
/// the download, which stops at one window of 65 535 bytes, is read to its end after them, whole.
///
/// Then the server is killed, or stopped with the stream still open: the documents of the answered `Put`s, the
/// blob, and at the stop those the stream's status counts, are in the file.
#[test]
fn a_put_stream_and_a_download_outlive_every_peer_that_comes_after_them() {
    const PEERS: usize = 400;
    let seed = seed();
    for killed in [true, false] {
        let context = format!(
            "a stream and a download at --max-connections 4, then a {}, seed {seed}",
            if killed { "kill" } else { "stop" }
        );
        let context = context.as_str();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let server = keyed(&path, &["--max-connections", "4"], context);
        let addr = server.addr;
        let data = drawn_bytes(&mut Rng::new(seed, 0x5355_0000), 4 << 20);
        let bearer = format!("Bearer {TEST_KEY}");
        let key = [("authorization", bearer.as_str())];

        let reference = a_collection_and_a_blob(addr, &data, context);

        let mut download = Peer::connect(addr, "the connection of the download");
        let blob = download.open_with("GetBlob", None, &key);
        download.send(blob, &prefixed(&get_blob_request(&reference)), true);
        download.until_data(blob, 65_535);
        let mut writer = Peer::connect(addr, "the connection of the stream");
        let stream = writer.open_with("Put", None, &key);
        let mut streamed = 0;
        let mut answered_puts = BTreeSet::new();

        let mut strangers = VecDeque::new();
        for n in 0..PEERS {
            if n % 40 == 0 {
                let message = put_request("notes", &[bare(&format!("d{streamed}"))]);
                writer.send(stream, &prefixed(&message), false);
                streamed += 1;
                let id = format!("a{n}");
                let put = writer.open_with("Put", None, &key);
                writer.send(put, &prefixed(&put_request("notes", &[bare(&id)])), true);
                let status = writer.answer(put).status(context);
                assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
                answered_puts.insert(id);
            }
            let mut stranger = TcpStream::connect(addr).unwrap();
            stranger.set_read_timeout(Some(LIMIT)).unwrap();
            // The server may have ended it by now.
            let _ = stranger.write_all(PREFACE);
            strangers.push_back(stranger);
            // The one that is two connects old was ended for this one: so the server has accepted it, and no
            // place is ever free.
            if strangers.len() > 2 {
                let _ = read_to_its_end(&mut strangers.pop_front().unwrap(), context);
            }
        }
        assert!(
            !download.has_answered(blob),
            "{context}: the download was not open meanwhile"
        );
        download.widen(blob, 8 << 20);
        let answer = download.answer(blob);
        let status = answer.status(context);
        assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
        // The message's prefix, then the field `data`: its tag, a length of four bytes, and the bytes.
        assert!(
            answer.data.get(10..10 + data.len()) == Some(data.as_slice()),
            "{context}: the blob read back, {} bytes of message, is another",
            answer.data.len()
        );

        let mut kept = answered_puts.clone();
        if killed {
            // A `Commit` beside the open stream: what was answered before it survives a kill, and what the stream
            // had put by then does too.
            let commit = writer.open_with("Commit", None, &key);
            writer.send(commit, &prefixed(&[]), true);
            let status = writer.answer(commit).status(context);
            assert_eq!(status.code(), Code::Ok, "{context}: {status:?}");
            server.kill();
        } else {
            server.signal("-TERM");
            let status = writer.answer(stream).status(context);
            assert_eq!(
                (error_code(&status), put_count(&status)),
                (Some("PERSIA_CLOSED"), Some(streamed.to_string().as_str())),
                "{context}: {status:?}"
            );
            kept.extend((0..streamed).map(|n| format!("d{n}")));
            drop((writer, download, strangers));
            let mut server = server;
            let exit = server.exit();
            assert_clean_stop(exit, &server.log(), context);
        }
        let db = on_disk(&path);
        let notes = db.collection("notes").unwrap();
        for id in &kept {
            assert!(notes.get(id).unwrap().is_some(), "{context}: lost {id}");
        }
        assert!(blob_in(&db, &reference).unwrap() == data, "{context}");
        verify(&path, context);
    }
}

/// SPEC §12.3 (ROADMAP 13.0.52): "A call that is admitted is never delayed, also while others of its connection
/// wait", with every stream of a connection but one waiting; and the wait cannot be escaped, nor made to cost the
/// server anything, by giving the streams up.
///
/// `--max-concurrent-requests 64`, so 64 streams a connection, on one raw connection:
///
/// 1. After the first refusals 63 calls with a wrong key wait, and a call with the key on the last stream is
///    answered while they do. The server starts the calls of a connection in no order, so some of the 63 may come
///    after the call that ends the row: at most sixteen of them are answered at once.
/// 2. 12 000 calls with a wrong key, 60 at a time, each given up before its refusal. The server's memory is what it was
///    after the first 1 200, within 8 MiB; the connection lives; and the next wrong call still waits a second.
/// 3. The connection serves the key as before.
#[test]
fn slowed_refusals_on_every_stream_delay_no_valid_call_and_cost_nothing_when_given_up() {
    let context = "every stream of a connection waits for its refusal";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = keyed(&path, &["--max-concurrent-requests", "64"], context);
    let pid = server.process.child.id();
    let mut peer = Peer::connect(server.addr, context);

    let mut attempt = 0;
    loop {
        // A call with the key first, so that the row starts here: some of an attempt before may have counted.
        served(&mut peer, context);
        until_slowed(&mut peer, context);
        let began = Instant::now();
        let waiting: Vec<u32> = (0..63)
            .map(|_| stats_with(&mut peer, UNKNOWN_TEST_KEY))
            .collect();
        served(&mut peer, context);
        let early = waiting.iter().filter(|stream| peer.has_answered(**stream));
        let (early, took) = (early.count(), began.elapsed());
        for stream in waiting {
            assert_unauthenticated(&peer.answer(stream).status(context), context);
        }
        assert!(began.elapsed() >= REFUSAL_WAIT, "{context}: nothing waited");
        if early <= usize::try_from(REFUSED_AT_ONCE).unwrap() {
            println!(
                "strangers: {context}: the key was served in {took:?}, beside 63 calls of which {early} were refused \
                 by then"
            );
            break;
        }
        // A machine that stalled for the second shows nothing.
        assert!(
            took >= REFUSAL_WAIT,
            "{context}: {early} of 63 refusals came {took:?} after their calls, before the call with the key"
        );
        attempt += 1;
        assert!(attempt < ATTEMPTS, "{context}: the key was never first");
    }

    served(&mut peer, context);
    until_slowed(&mut peer, context);
    let mut resident = Vec::new();
    let began = Instant::now();
    for batch in 0..200 {
        let given_up: Vec<u32> = (0..60)
            .map(|_| stats_with(&mut peer, UNKNOWN_TEST_KEY))
            .collect();
        // The server takes the calls of a connection in their order, so once it has answered this one it has taken
        // them. The transport ends a connection that gives up more than 20 it has not taken (`too_many_resets`).
        assert_eq!(health_over_http2(&mut peer, "/livez", context), "200");
        for stream in given_up {
            peer.cancel(stream);
        }
        peer.round_trip();
        if batch == 19 || batch == 199 {
            resident.push(of_the_process(pid, "VmRSS"));
        }
    }
    println!(
        "strangers: {context}: 12000 given up in {:?}; resident after 1200 and at the end: {resident:?} kB",
        began.elapsed()
    );
    assert_memory_is_held(&resident, 8 * 1024, context);
    assert!(peer.goaways.is_empty(), "{context}: {:?}", peer.goaways);
    let sent = Instant::now();
    let stream = stats_with(&mut peer, UNKNOWN_TEST_KEY);
    assert_unauthenticated(&peer.answer(stream).status(context), context);
    let took = sent.elapsed();
    assert!(
        took >= REFUSAL_WAIT,
        "{context}: a refusal came {took:?} after its call: giving calls up ended the row"
    );
    served(&mut peer, context);
    drop(peer);
    server.stop_cleanly(context);
}

/// SPEC §12.2 "Load" (ROADMAP 13.0.54) for a refusal that waited (13.0.52): the server reads the message of a refused
/// call "until 1 second after the refusal", so a peer that sends its message behind the refusal does not lose
/// its connection, however many calls are refused.
///
/// 4 500 calls on one connection, over the 4 177 whose messages fill the transport's budget (`defects`), 900 at a
/// time under `--max-concurrent-requests 1000`, so that a second passes five times and not 4 500. The peer sends
/// each message once it has read the refusal, as the one of `defects` does, in a frame that does not end the stream
/// and an empty one that does.
///
/// The server first counted that second from the call, so it was over when the refusal went out: every message kept
/// its charge, and the connection ended at the 4 178th with `ENHANCE_YOUR_CALM`, `too_many_data_frames`.
#[test]
fn slowed_refusals_whose_messages_come_behind_them_do_not_end_their_connection() {
    let context = "messages behind slowed refusals";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = keyed(&path, &["--max-concurrent-requests", "1000"], context);
    let mut peer = Peer::connect(server.addr, context);
    until_slowed(&mut peer, context);
    let wrong = format!("Bearer {UNKNOWN_TEST_KEY}");
    let mut refused = 0;
    for _ in 0..5 {
        let streams: Vec<u32> = (0..900)
            .map(|_| peer.open_with("Stats", None, &[("authorization", &wrong)]))
            .collect();
        for stream in streams {
            let Some(answer) = peer.answer_or_the_end(stream) else {
                panic!(
                    "{context}: the connection ended after {refused} refused calls: {:?}",
                    peer.goaways
                );
            };
            assert_unauthenticated(&answer.status(context), context);
            refused += 1;
            // A write that fails is the connection's end, which the next read says.
            let _ = peer
                .try_send(stream, &prefixed(&[]), false)
                .and_then(|()| peer.try_send(stream, &[], true));
        }
    }
    assert!(peer.goaways.is_empty(), "{context}: {:?}", peer.goaways);
    served(&mut peer, context);
    drop(peer);
    server.stop_cleanly(context);
}

/// SPEC §14 with §12.3: "A refusal that waits [...] is sent at once when the stop begins", and what a peer with no
/// credentials does holds no stop. In cleartext and over TLS, `--max-connections 16`, SIGTERM while two threads
/// connect as fast as the server accepts, each connection ending an older one: silent peers, and over TLS peers in
/// the middle of their handshake. (In cleartext a peer that sent a byte and then nothing holds a stop to its bound,
/// or for the 30 seconds in which the transport waits for a request, with a flood or without: measured, one peer
/// that sent `P` held a stop for 29.7 s under this bound. SPEC §14: "a peer that never answers".)
///
/// In cleartext a peer is there too that called once with the key, so nothing replaces it, and that then has a
/// hundred refusals waiting, half of them for calls whose streams it never ends. It reads every one of them less
/// than a second after its call, so the stop sent them, and then the end of its connection, which it keeps open.
///
/// The server exits 0, and its log, under `--shutdown-timeout 60`, does not say that the bound cut anything.
#[test]
fn a_stop_waits_neither_for_slowed_refusals_nor_for_peers_that_never_stop_connecting() {
    let seed = seed();
    for asked in [None, Some(Asked::Both)] {
        for attempt in 1.. {
            let context = format!("a stop under a flood ({asked:?}), seed {seed}");
            let context = context.as_str();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("app.persia");
            let flags = ["--max-connections", "16", "--shutdown-timeout", "60"];
            let mut server = match asked {
                Some(asked) => secured(&path, asked, &flags, context),
                None => keyed(&path, &flags, context),
            };
            let addr = server.addr;
            let mut slowed = asked.is_none().then(|| {
                let mut peer = Peer::connect(addr, context);
                served(&mut peer, context);
                until_slowed(&mut peer, context);
                peer
            });

            let kinds = held_by_strangers(asked.is_some());
            // In cleartext the silent peers alone.
            let kinds = kinds.split_at(if asked.is_some() { 3 } else { 1 }).0;
            let (made, done) = (AtomicUsize::new(0), AtomicBool::new(false));
            let (exit, cut_short) = std::thread::scope(|scope| {
                for thread in 0..2 {
                    let rng = Rng::new(seed, 0x5356_0000 | thread);
                    let (done, made) = (&done, &made);
                    scope.spawn(move || flooding(addr, kinds, rng, done, made));
                }
                let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let began = Instant::now();
                    while made.load(Ordering::SeqCst) < 200 {
                        assert!(began.elapsed() < LIMIT, "{context}: the flood stalled");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let sent = Instant::now();
                    let waiting: Vec<u32> = slowed.as_mut().map_or_else(Vec::new, |peer| {
                        let wrong = format!("Bearer {UNKNOWN_TEST_KEY}");
                        let streams = (0..100).map(|n| {
                            let stream =
                                peer.open_with("Stats", None, &[("authorization", &wrong)]);
                            peer.send(stream, &prefixed(&[]), n % 2 == 0);
                            stream
                        });
                        let streams = streams.collect();
                        peer.round_trip();
                        streams
                    });
                    server.signal("-TERM");
                    if let Some(peer) = &mut slowed {
                        for stream in waiting {
                            let status = peer.answer(stream).status(context);
                            assert_unauthenticated(&status, context);
                        }
                    }
                    let took = sent.elapsed();
                    if let Some(peer) = &mut slowed {
                        let _ = peer.until_closed();
                    }
                    (server.exit(), took)
                }));
                // The threads end also when a check failed: the scope joins them.
                done.store(true, Ordering::SeqCst);
                run.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            });
            let log = server.log();
            assert_clean_stop(exit, &log, context);
            assert_no_secret_in(&log, context);
            println!(
                "strangers: {context}: {} connections of the flood; the refusals that waited were read {cut_short:?} \
                 after the first call",
                made.into_inner()
            );
            if asked.is_some() || cut_short < REFUSAL_WAIT {
                break;
            }
            // A machine that stalled for a second shows nothing of these.
            assert!(
                attempt < ATTEMPTS,
                "{context}: in {ATTEMPTS} attempts the refusals took a second or more after their calls"
            );
        }
    }
}
