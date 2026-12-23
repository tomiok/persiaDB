//! `CloudStorage` over the real S3 path (`object_store`'s S3 client, Persia's reqwest client, the I/O thread) against
//! in-process HTTP/1.1 servers that keep connections alive (ROADMAP 12.1.1; SPEC §10.1, §10.1.2): pooled connection
//! reuse, a server closing a kept-alive connection, a request cut off after it was read (and maybe applied), several
//! callers in flight at once on the one I/O thread, a body of a few MiB, paginated listings, and a random workload
//! against `MiniS3` with seeded faults checked against a model. No emulator (ROADMAP 12.2.4), no sleeps.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
// Helpers of these tests fail them by panicking, and seeded test data is cut to bytes on purpose.
#![allow(clippy::panic, clippy::cast_possible_truncation)]

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use bytes::Bytes;
use common::{Fault, MiniS3, Reply, Response, Rng, Server, bounded, seed};
use persia_storage::retry::RetryPolicy;
use persia_storage::{Error, ErrorKind, Key, KeyPrefix, PutOutcome, Storage};

const LIMIT: Duration = Duration::from_secs(120);

/// Enough attempts that a seeded fault rate of a few percent never exhausts them (the store's own policy is what is
/// under test; the clock is manual, so no attempt waits).
const PATIENT: RetryPolicy = RetryPolicy {
    max_attempts: 40,
    base_delay: Duration::from_millis(50),
    max_delay: Duration::from_secs(5),
};

fn key(name: &str) -> Key {
    Key::new(name).unwrap()
}

/// A GET answers with the object's path as its body, so each caller can tell its own answer from another's; anything
/// else gets an empty 200, as S3 answers a PUT. (A PUT answer with a body `object_store` does not read would make hyper
/// discard the connection instead of pooling it: a server artifact, not the store's behaviour.)
fn echo_path(r: &common::Request) -> Reply {
    if r.method == "GET" {
        Reply::Respond(Response::new(200).body(r.target.clone()))
    } else {
        Reply::Respond(Response::new(200))
    }
}

/// One caller's sequential calls go over pooled, kept-alive connections instead of a connection each. Not exactly one:
/// hyper returns a connection to its pool on the I/O thread just after the caller has its answer, so a next call can
/// find the pool empty and start a connection, which then waits unused in the pool (seen under load: 2 connections, all
/// 25 requests on the first). The bound below (at least half the calls on a connection that already carried one) has a
/// wide margin: every run measured 24 of 25, alone and with 3 test binaries running.
#[test]
fn sequential_calls_reuse_pooled_connections() {
    let server = Server::start(echo_path);
    let store = server.store(RetryPolicy::NONE, 1);
    for i in 0..20 {
        let got = store.get(&key(&format!("segments/c/{i}.seg"))).unwrap();
        assert_eq!(got, format!("/bucket/apps/segments/c/{i}.seg"));
    }
    for i in 0..5 {
        store
            .put(&key(&format!("wal/{i}.wal")), Bytes::from(vec![7; 1000]))
            .unwrap();
    }
    let seen = server.seen();
    assert_eq!(seen.len(), 25);
    let reused = seen.iter().filter(|s| s.nth > 0).count();
    println!(
        "25 sequential calls: {reused} on a reused connection, {} connections opened",
        server.connections()
    );
    assert!(
        reused >= 13,
        "calls should reuse pooled connections: {seen:?}"
    );
    assert!(
        seen[20..]
            .iter()
            .all(|s| s.method == "PUT" && s.body_len == 1000)
    );
}

/// Every connection serves one request, answered without `Connection: close`, and is then closed by the server, so
/// each call after the first starts while the store's pool still holds a connection the server has closed. Returns the
/// failed calls. `spin` adds that many busy threads (CPU contention widens the window in which the pool has not yet
/// seen the close).
fn calls_after_server_closes(
    policy: RetryPolicy,
    calls: usize,
    spin: usize,
) -> (Server, Vec<String>) {
    let server =
        Server::start(|r| Reply::RespondThenClose(Response::new(200).body(r.target.clone())));
    let store = server.store(policy, 2);
    let stop = Arc::new(AtomicBool::new(false));
    let spinners: Vec<_> = (0..spin)
        .map(|_| {
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    let mut failures = Vec::new();
    let mut closes = 0;
    for i in 0..calls {
        match store.get(&key(&format!("k/{i}"))) {
            Ok(got) => assert_eq!(got, format!("/bucket/apps/k/{i}")),
            Err(err) => failures.push(format!("call {i}: {:?} {err:?}", err.kind())),
        }
        // Every connection the server answered on is closed before the next call starts (a call that failed before
        // reaching the server left nothing to close).
        while closes < server.seen().len() {
            server.wait_server_close();
            closes += 1;
        }
    }
    stop.store(true, Ordering::Relaxed);
    for s in spinners {
        s.join().unwrap();
    }
    println!(
        "{calls} calls, {} connections, {} requests, {} failures",
        server.connections(),
        server.seen().len(),
        failures.len()
    );
    (server, failures)
}

/// With the store's policy, every call succeeds, and the server saw each call exactly once: an attempt that met the
/// closed connection never reached it (so it cannot have been applied), and the store's retry sent it again.
#[test]
fn a_kept_alive_connection_the_server_closed_between_calls_is_retried_by_the_store() {
    const CALLS: usize = 300;
    let (server, failures) = calls_after_server_closes(RetryPolicy::default(), CALLS, 0);
    assert!(failures.is_empty(), "{failures:#?}");
    assert_eq!(server.seen().len(), CALLS);
}

/// The same with no retries in the store's policy (SPEC §10.1.2, "Retries"): the HTTP stack does not resend a request
/// written to a pooled connection the server had already closed (hyper reports `IncompleteMessage`), so such a call
/// fails, now and then: a race between the pool noticing the close and the next checkout, measured 0-4 of 1000 calls
/// alone, 0-6 of 200 with other test binaries running (found in the 12.1.1 integration pass). What SPEC promises
/// holds on every run: each such failure is `Transient`, and the server never saw that request, so it was not applied.
#[test]
fn a_kept_alive_connection_the_server_closed_between_calls_fails_transient_and_unapplied_without_retries()
 {
    const CALLS: usize = 1000;
    let spin = thread::available_parallelism().map_or(4, std::num::NonZero::get) * 2;
    let (server, failures) = calls_after_server_closes(RetryPolicy::NONE, CALLS, spin);
    for failure in &failures {
        assert!(failure.contains(": Transient "), "{failure}");
    }
    assert_eq!(
        server.seen().len(),
        CALLS - failures.len(),
        "a failed call reached the server: {failures:#?}"
    );
}

/// The server reads a request on a kept-alive connection and closes it without answering: that request was sent (and
/// may have been applied), so nothing below the store may resend it. With no retries it is `Transient`; with the
/// store's policy it is retried on a new connection and succeeds. (The cut-off is the second request the server reads,
/// whichever connection it came on: it is normally the first connection, reused, but a spare connection the pool
/// opened while the first was being returned can carry it; the semantics are the same.)
#[test]
fn a_request_cut_off_on_a_kept_alive_connection_is_transient_and_only_the_store_retries_it() {
    // Without retries: the second request is cut off.
    let server = Server::start(|r| {
        if r.seq == 1 {
            Reply::Drop
        } else {
            Reply::Respond(Response::new(200).body("ok"))
        }
    });
    let store = server.store(RetryPolicy::NONE, 3);
    assert_eq!(store.get(&key("a")).unwrap(), "ok");
    let err = store.get(&key("b")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Transient, "{err:?}");
    assert_eq!(
        server.seen().len(),
        2,
        "nothing below the store resent the cut-off request"
    );
    // The store still works: a fresh connection.
    assert_eq!(store.get(&key("c")).unwrap(), "ok");

    // With the policy: one more request, on a second connection.
    let server = Server::start(|r| {
        if r.seq == 1 {
            Reply::Drop
        } else {
            Reply::Respond(Response::new(200).body("ok"))
        }
    });
    let store = server.store(RetryPolicy::default(), 3);
    assert_eq!(store.get(&key("a")).unwrap(), "ok");
    assert_eq!(store.get(&key("b")).unwrap(), "ok");
    assert_eq!(server.seen().len(), 3);
    // The cut-off connection cannot carry the retry.
    assert!(server.connections() >= 2);
}

/// A conditional create that the server applies and then cuts off: the client cannot tell it was applied. The store
/// repeats it, finds the object (412), reads it back, finds its own bytes and reports `Created` (SPEC §10.1's
/// ambiguity rule, over a real dropped connection).
#[test]
fn a_conditional_create_applied_then_cut_off_resolves_to_created() {
    let (server, s3) = MiniS3::start(1000, |r| {
        if r.method == "PUT" && r.seq == 0 {
            Fault::DropAfterApply
        } else {
            Fault::None
        }
    });
    let store = server.store(RetryPolicy::default(), 4);
    let k = key("manifests/00000000000000000001.mf");
    assert_eq!(
        store.put_if_absent(&k, "m1".into()).unwrap(),
        PutOutcome::Created
    );
    let methods: Vec<String> = server.seen().into_iter().map(|s| s.method).collect();
    assert_eq!(methods, ["PUT", "PUT", "GET"]);
    // Another writer's create now finds it: AlreadyExists.
    assert_eq!(
        store.put_if_absent(&k, "m2".into()).unwrap(),
        PutOutcome::AlreadyExists
    );
    assert_eq!(
        s3.objects()["apps/manifests/00000000000000000001.mf"],
        b"m1"
    );
}

/// One caller's response is held by the server while another caller's call runs to its end: the one I/O thread
/// serves calls concurrently (a held call does not block the store). Sequenced with channels.
#[test]
fn a_held_response_does_not_block_another_callers_call() {
    let (arrived_tx, arrived_rx) = mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
    let (arrived_tx, release_rx) = (Mutex::new(arrived_tx), Mutex::new(release_rx));
    let server = Server::start(move |r| {
        if r.target.ends_with("/slow") {
            arrived_tx.lock().unwrap().send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Reply::Respond(Response::new(200).body("slow"))
        } else {
            Reply::Respond(Response::new(200).body("fast"))
        }
    });
    let store = Arc::new(server.store(RetryPolicy::NONE, 5));
    let slow = {
        let store = Arc::clone(&store);
        thread::spawn(move || store.get(&key("slow")))
    };
    arrived_rx
        .recv_timeout(LIMIT)
        .expect("HANG: the slow request never arrived");
    let fast = bounded("a call while another is held", LIMIT, {
        let store = Arc::clone(&store);
        move || store.get(&key("fast"))
    });
    assert_eq!(fast.unwrap(), "fast");
    release_tx.send(()).unwrap();
    assert_eq!(slow.join().unwrap().unwrap(), "slow");
    assert_eq!(
        server.connections(),
        2,
        "the held connection is busy: the second call needs its own"
    );
}

/// 16 callers, 25 calls each, against a kept-alive server: each gets exactly its own answer.
#[test]
fn concurrent_callers_each_get_their_own_answer() {
    const THREADS: usize = 16;
    const CALLS: usize = 25;
    let seed = seed("concurrent_callers_each_get_their_own_answer", 0x5EED_0101);
    let server = Server::start(echo_path);
    let store = Arc::new(server.store(RetryPolicy::NONE, seed));
    bounded("16 concurrent callers", LIMIT, {
        let store = Arc::clone(&store);
        move || {
            let workers: Vec<_> = (0..THREADS)
                .map(|t| {
                    let store = Arc::clone(&store);
                    let mut rng = Rng::new(seed ^ t as u64);
                    thread::spawn(move || {
                        for i in 0..CALLS {
                            let name = format!("t{t}/{}/{i}", rng.below(1000));
                            let got = store.get(&key(&name)).unwrap();
                            assert_eq!(
                                got,
                                format!("/bucket/apps/{name}"),
                                "seed {seed} thread {t} call {i}"
                            );
                        }
                    })
                })
                .collect();
            for w in workers {
                w.join().unwrap();
            }
        }
    });
    println!(
        "{} requests over {} connections",
        server.seen().len(),
        server.connections()
    );
    assert_eq!(server.seen().len(), THREADS * CALLS);
}

/// A body of a few MiB (not a multiple of anything) goes up and comes back byte for byte, whole and by range.
#[test]
fn a_body_of_a_few_mib_round_trips_through_http() {
    const LEN: usize = 4 * 1024 * 1024 + 12_345;
    let seed = seed("a_body_of_a_few_mib_round_trips_through_http", 0x5EED_0102);
    let data = Bytes::from(Rng::new(seed).bytes(LEN));
    let (server, s3) = MiniS3::start(1000, |_| Fault::None);
    let store = server.store(RetryPolicy::NONE, seed);
    let k = key("segments/c/00000000000000000000000000000002.seg");
    store.put(&k, data.clone()).unwrap();
    let requests = server.seen();
    assert_eq!(requests[0].body_len, LEN, "{requests:?}");
    assert_eq!(
        s3.objects()["apps/segments/c/00000000000000000000000000000002.seg"].len(),
        LEN
    );
    let got = store.get(&k).unwrap();
    assert_eq!(got.len(), LEN);
    assert!(got == data, "the downloaded bytes differ (seed {seed})");
    let (start, end) = (1_000_003_u64, 3_500_017_u64);
    let part = store.get_range(&k, start..end).unwrap();
    assert_eq!(part.len() as u64, end - start);
    assert!(*part == data[start as usize..end as usize]);
    // The last byte alone, and a range running past the end (ShortRead with what the object has).
    assert_eq!(
        &*store.get_range(&k, LEN as u64 - 1..LEN as u64).unwrap(),
        &data[LEN - 1..]
    );
    let err = store
        .get_range(&k, LEN as u64 - 10..LEN as u64 + 10)
        .unwrap_err();
    assert!(
        matches!(err, Error::ShortRead { returned: 10, .. }),
        "{err:?}"
    );
    // Same bytes as a conditional create's read-back: Created, after a 412 and a GET of 4 MiB.
    assert_eq!(
        store.put_if_absent(&k, data.clone()).unwrap(),
        PutOutcome::Created
    );
}

/// A listing spread over many pages (3 entries a page), with subdirectories to descend into, returns every key
/// under the prefix, sorted, and nothing else.
#[test]
fn a_listing_over_many_pages_and_directories_is_complete() {
    let seed = seed(
        "a_listing_over_many_pages_and_directories_is_complete",
        0x5EED_0103,
    );
    let mut rng = Rng::new(seed);
    let (server, _s3) = MiniS3::start(3, |_| Fault::None);
    let store = server.store(RetryPolicy::NONE, seed);
    let mut model = BTreeMap::new();
    for _ in 0..120 {
        let name = format!(
            "segments/c{}/{:02}/s{}",
            rng.below(3),
            rng.below(12),
            rng.below(4)
        );
        let len = rng.index(6);
        store.put(&key(&name), Bytes::from(vec![1; len])).unwrap();
        model.insert(name, len as u64);
    }
    // A sibling outside the listed prefix, and an object at the store's root.
    store
        .put(&key("segmentsX/c0/00/s0"), Bytes::from_static(b"x"))
        .unwrap();
    store
        .put(&key("manifests/1.mf"), Bytes::from_static(b"m"))
        .unwrap();
    for prefix in [
        "segments/",
        "segments/c1",
        "segments/c2/0",
        "segments/c0/11/",
        "",
    ] {
        let got: Vec<(String, u64)> = store
            .list(&KeyPrefix::new(prefix).unwrap())
            .unwrap()
            .into_iter()
            .map(|m| (m.key.as_str().to_owned(), m.size))
            .collect();
        let mut want: Vec<(String, u64)> = model
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        for (extra, size) in [("segmentsX/c0/00/s0", 1), ("manifests/1.mf", 1)] {
            if extra.starts_with(prefix) {
                want.push((extra.to_owned(), size));
            }
        }
        want.sort();
        assert_eq!(got, want, "seed {seed} prefix {prefix:?}");
    }
    println!(
        "{} list pages served",
        server
            .seen()
            .iter()
            .filter(|s| s.target.contains("list-type=2"))
            .count()
    );
}

/// A random workload from 4 threads against `MiniS3`, which injects seeded faults: 503s, connections cut before or
/// after a request is applied, and kept-alive connections closed after an answer. Every call must succeed (the
/// store's policy retries) with the answer a sequential model gives, and the server's final objects must equal the
/// model's.
#[test]
fn a_workload_under_injected_faults_matches_a_model() {
    const THREADS: usize = 4;
    const OPS: usize = 250;
    let seed = seed(
        "a_workload_under_injected_faults_matches_a_model",
        0x5EED_0104,
    );
    let fault_seed = seed;
    let (server, s3) = MiniS3::start(4, move |r| {
        // A pure function of the request's global position, so the schedule is the seed's.
        let mut rng = Rng::new(fault_seed ^ (r.seq as u64).wrapping_mul(0x2545_F491_4F6C_DD1D));
        match rng.below(100) {
            0..=3 => Fault::Unavailable,
            4..=6 => Fault::DropBeforeApply,
            7..=9 => Fault::DropAfterApply,
            10..=14 => Fault::CloseAfterAnswer,
            _ => Fault::None,
        }
    });
    let store = Arc::new(server.store(PATIENT, seed));
    let models = bounded(
        "4 threads x 250 calls under faults",
        Duration::from_secs(300),
        {
            let store = Arc::clone(&store);
            move || {
                let workers: Vec<_> = (0..THREADS)
                    .map(|t| {
                        let store = Arc::clone(&store);
                        thread::spawn(move || workload(&*store, t, seed, OPS))
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|w| w.join().unwrap())
                    .collect::<Vec<_>>()
            }
        },
    );
    let mut want = BTreeMap::new();
    for model in models {
        for (k, v) in model {
            want.insert(format!("apps/{k}"), v);
        }
    }
    assert_eq!(s3.objects(), want, "seed {seed}");
    println!(
        "{} requests over {} connections; faults injected: {:?}",
        server.seen().len(),
        server.connections(),
        s3.injected.lock().unwrap()
    );
}

fn workload(store: &dyn Storage, t: usize, seed: u64, ops: usize) -> BTreeMap<String, Vec<u8>> {
    let mut rng = Rng::new(seed.rotate_left(17) ^ t as u64);
    let mut model: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for op in 0..ops {
        let name = format!("w{t}/{}/k{}", rng.below(2), rng.below(8));
        let k = key(&name);
        let data = vec![b'a' + rng.below(3) as u8; 1 + rng.index(4)];
        let ctx = format!("seed {seed} thread {t} op {op} key {name}");
        match rng.below(7) {
            0 | 1 => {
                store
                    .put(&k, Bytes::from(data.clone()))
                    .unwrap_or_else(|e| panic!("{ctx}: {e:?}"));
                model.insert(name, data);
            }
            2 => {
                let got = store
                    .put_if_absent(&k, Bytes::from(data.clone()))
                    .unwrap_or_else(|e| panic!("{ctx}: {e:?}"));
                let want = match model.get(&name) {
                    None => {
                        model.insert(name, data);
                        PutOutcome::Created
                    }
                    Some(found) if *found == data => PutOutcome::Created,
                    Some(_) => PutOutcome::AlreadyExists,
                };
                assert_eq!(got, want, "{ctx}");
            }
            3 | 4 => match (store.get(&k), model.get(&name)) {
                (Ok(got), Some(want)) => assert_eq!(&got[..], &want[..], "{ctx}"),
                (Err(Error::NotFound { .. }), None) => {}
                (got, want) => panic!("{ctx}: got {got:?}, model {want:?}"),
            },
            5 => {
                store.delete(&k).unwrap_or_else(|e| panic!("{ctx}: {e:?}"));
                model.remove(&name);
            }
            _ => {
                let prefix = format!("w{t}/");
                let got: Vec<(String, u64)> = store
                    .list(&KeyPrefix::new(prefix.clone()).unwrap())
                    .unwrap_or_else(|e| panic!("{ctx}: {e:?}"))
                    .into_iter()
                    .map(|m| (m.key.as_str().to_owned(), m.size))
                    .collect();
                let want: Vec<(String, u64)> = model
                    .iter()
                    .map(|(k, v)| (k.clone(), v.len() as u64))
                    .collect();
                assert_eq!(got, want, "{ctx}");
            }
        }
    }
    model
}

/// Rounds of 6 writers released together on one manifest key over HTTP, while `MiniS3` cuts connections before and
/// after applying requests: whatever the faults, exactly one writer sees `Created` (a writer whose create was applied
/// and cut off finds its own bytes on the read-back), the others `AlreadyExists`, and the object holds the winner's
/// bytes (SPEC §10.1, §10.4).
#[test]
fn concurrent_conditional_creates_over_http_have_one_winner_under_faults() {
    const WRITERS: usize = 6;
    const ROUNDS: usize = 40;
    let seed = seed(
        "concurrent_conditional_creates_over_http_have_one_winner_under_faults",
        0x5EED_0105,
    );
    let (server, s3) = MiniS3::start(1000, move |r| {
        let mut rng = Rng::new(seed ^ (r.seq as u64).wrapping_mul(0x2545_F491_4F6C_DD1D));
        match rng.below(100) {
            0..=7 => Fault::DropAfterApply,
            8..=11 => Fault::DropBeforeApply,
            12..=15 => Fault::Unavailable,
            _ => Fault::None,
        }
    });
    let store = Arc::new(server.store(PATIENT, seed));
    bounded(
        "conditional create rounds under faults",
        Duration::from_secs(300),
        {
            let store = Arc::clone(&store);
            move || {
                for round in 0..ROUNDS {
                    let k = key(&format!("manifests/{round:020}.mf"));
                    let barrier = Arc::new(std::sync::Barrier::new(WRITERS));
                    let workers: Vec<_> = (0..WRITERS)
                        .map(|w| {
                            let (store, k, barrier) =
                                (Arc::clone(&store), k.clone(), Arc::clone(&barrier));
                            let data = Bytes::from(format!("manifest {round} by writer {w}"));
                            thread::spawn(move || {
                                barrier.wait();
                                let out =
                                    store.put_if_absent(&k, data.clone()).unwrap_or_else(|e| {
                                        panic!("seed {seed} round {round} writer {w}: {e:?}")
                                    });
                                (out, data)
                            })
                        })
                        .collect();
                    let outcomes: Vec<(PutOutcome, Bytes)> =
                        workers.into_iter().map(|w| w.join().unwrap()).collect();
                    let winners: Vec<&Bytes> = outcomes
                        .iter()
                        .filter(|(o, _)| *o == PutOutcome::Created)
                        .map(|(_, d)| d)
                        .collect();
                    assert_eq!(winners.len(), 1, "seed {seed} round {round}: {outcomes:?}");
                    assert_eq!(
                        &store.get(&k).unwrap(),
                        winners[0],
                        "seed {seed} round {round}"
                    );
                }
            }
        },
    );
    println!(
        "{} requests over {} connections; faults injected: {:?}",
        server.seen().len(),
        server.connections(),
        s3.injected.lock().unwrap()
    );
}
