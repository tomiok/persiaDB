//! The life of a store's threads (ROADMAP 12.1.1; SPEC §10.1.2 "Threads", ADR-0078 decision 4): opening and dropping
//! many stores leaves none of their threads behind and never hangs; a call in flight when another owner lets go of
//! the store ends; a dropped store with pooled connections drops promptly. Threads are counted by name in
//! `/proc/self/task`, so the tests of this file run one at a time (a lock), and no other test binary's stores are seen.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
// Helpers of these tests fail them by panicking, and seeded test data is cut to bytes on purpose.
#![allow(clippy::panic, clippy::cast_possible_truncation)]

mod common;

use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use common::{
    Fault, MiniS3, Reply, Response, Server, bounded, store_at, store_threads, wait_no_store_threads,
};
use persia_cloud::{CloudOptions, CloudStorage, Environment};
use persia_storage::retry::RetryPolicy;
use persia_storage::{CloudUrl, ErrorKind, Key, Storage};

const LIMIT: Duration = Duration::from_secs(300);
/// The bound `Drop` waits for the thread (SPEC §10.1.2): a drop that takes this long left its thread behind.
const DROP_WAIT: Duration = Duration::from_secs(5);

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn key(name: &str) -> Key {
    Key::new(name).unwrap()
}

/// Drops `store` and returns how long it took.
fn timed_drop(store: CloudStorage) -> Duration {
    let start = Instant::now();
    drop(store);
    start.elapsed()
}

/// Drops `store`, then waits until its threads have left the thread list (panicking if they do not within twice the
/// drop bound). Returns how long the drop took and how long the threads stayed listed after it.
fn drop_and_reap(store: CloudStorage) -> (Duration, Duration) {
    let took = timed_drop(store);
    (took, wait_no_store_threads(DROP_WAIT * 2))
}

#[test]
fn opening_and_dropping_many_stores_leaves_no_thread_behind() {
    let _serial = serial();
    // No store is alive (another test's may still be leaving the thread list).
    wait_no_store_threads(DROP_WAIT * 2);
    let (server, _s3) = MiniS3::start(1000, |_| Fault::None);
    let localhost = server.localhost_endpoint();
    let endpoint = server.endpoint.clone();
    let slowest = bounded("300 stores opened, used and dropped", LIMIT, move || {
        let mut slowest = Duration::ZERO;
        let mut most_threads = 0;
        let mut lingered = Duration::ZERO;
        let mut phases = Vec::new();
        let mut phase = Instant::now();
        // In memory, with calls.
        for i in 0..100 {
            let store = CloudStorage::in_memory(
                &CloudUrl::parse("s3://bucket/apps").unwrap(),
                CloudOptions::new(),
            )
            .unwrap();
            store.put(&key(&format!("k/{i}")), "v".into()).unwrap();
            assert_eq!(store.get(&key(&format!("k/{i}"))).unwrap(), "v");
            let (took, listed) = drop_and_reap(store);
            slowest = slowest.max(took);
            lingered = lingered.max(listed);
        }
        phases.push(("100 in memory", phase.elapsed()));
        phase = Instant::now();
        // Over HTTP to a name (`localhost`), resolved on the runtime's blocking pool, with pooled connections.
        for i in 0..50 {
            let store = store_at(&localhost, RetryPolicy::NONE, i);
            store.put(&key("k"), "v".into()).unwrap();
            assert_eq!(store.get(&key("k")).unwrap(), "v");
            most_threads = most_threads.max(store_threads());
            let (took, listed) = drop_and_reap(store);
            slowest = slowest.max(took);
            lingered = lingered.max(listed);
        }
        phases.push(("50 over http://localhost", phase.elapsed()));
        phase = Instant::now();
        // Over HTTP to an address literal.
        for i in 0..50 {
            let store = store_at(&endpoint, RetryPolicy::NONE, i);
            assert_eq!(store.get(&key("k")).unwrap(), "v");
            let (took, listed) = drop_and_reap(store);
            slowest = slowest.max(took);
            lingered = lingered.max(listed);
        }
        phases.push(("50 over http://127.0.0.1", phase.elapsed()));
        phase = Instant::now();
        // Opened against the provider's own endpoint and never called: no request, nothing to wait for.
        for _ in 0..100 {
            let store = CloudStorage::open(
                &CloudUrl::parse("s3://bucket/apps").unwrap(),
                CloudOptions::new()
                    .region("eu-west-1")
                    .environment(Environment::empty()),
            )
            .unwrap();
            let (took, listed) = drop_and_reap(store);
            slowest = slowest.max(took);
            lingered = lingered.max(listed);
        }
        phases.push(("100 opened, never called", phase.elapsed()));
        println!("time per phase: {phases:?}");
        println!(
            "most store threads while one store was alive: {most_threads}; slowest drop {slowest:?}; longest a joined thread stayed listed: {lingered:?}"
        );
        assert!(most_threads >= 1);
        slowest
    });
    assert!(
        slowest < DROP_WAIT,
        "a drop took {slowest:?}: it hit the bound and left its thread behind"
    );
    let left = common::thread_names()
        .into_iter()
        .filter(|n| n.starts_with("persia-cloud"))
        .collect::<Vec<_>>();
    assert!(
        left.is_empty(),
        "threads left behind after every store was dropped: {left:?}"
    );
}

/// Two owners of one store (an `Arc`): a call is in flight on one thread, held by the server, while the other owner
/// drops its handle. The call still ends with the server's answer, the last owner then drops the store on the calling
/// thread, and its threads are gone. (A store cannot be dropped while a call borrows it: the borrow checker forbids
/// it, so this is the nearest a safe caller gets.)
#[test]
fn a_call_in_flight_when_another_owner_lets_go_ends_and_the_store_then_drops() {
    let _serial = serial();
    let (arrived_tx, arrived_rx) = mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = mpsc::sync_channel::<Reply>(1);
    let (arrived_tx, release_rx) = (Mutex::new(arrived_tx), Mutex::new(release_rx));
    let server = Server::start(move |_| {
        arrived_tx.lock().unwrap().send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap()
    });
    for (round, reply, ok) in [
        (0, Reply::Respond(Response::new(200).body("late")), true),
        (1, Reply::Drop, false),
        (2, Reply::Respond(Response::new(503)), false),
    ] {
        let store = Arc::new(server.store(RetryPolicy::NONE, round));
        let caller = {
            let store = Arc::clone(&store);
            thread::spawn(move || {
                let out = store.get(&key("held"));
                // This thread holds the last owner now: the store drops here, off the I/O thread.
                let start = Instant::now();
                drop(store);
                (out, start.elapsed())
            })
        };
        arrived_rx
            .recv_timeout(LIMIT)
            .expect("HANG: the request never arrived");
        drop(store);
        release_tx.send(reply).unwrap();
        let (out, dropped_in) = bounded(
            "the held call after the other owner let go",
            LIMIT,
            move || caller.join().unwrap(),
        );
        match out {
            Ok(got) => {
                assert!(ok, "round {round}: {got:?}");
                assert_eq!(got, "late");
            }
            Err(err) => {
                assert!(!ok, "round {round}: {err:?}");
                assert_eq!(err.kind(), ErrorKind::Transient, "round {round}: {err:?}");
            }
        }
        assert!(
            dropped_in < DROP_WAIT,
            "round {round}: the last drop took {dropped_in:?}"
        );
        // Panics if the store's threads outlived it.
        wait_no_store_threads(DROP_WAIT * 2);
    }
}

/// A store whose pooled connections are open (the server keeps them alive and never closes them) drops promptly:
/// its runtime does not wait for idle connections.
#[test]
fn a_store_with_idle_pooled_connections_drops_promptly() {
    let _serial = serial();
    let server = Server::start(|_| Reply::Respond(Response::new(200).body("x")));
    let store = Arc::new(server.store(RetryPolicy::NONE, 9));
    // Several connections: concurrent calls, each held open afterwards by the pool.
    let workers: Vec<_> = (0..8)
        .map(|i| {
            let store = Arc::clone(&store);
            thread::spawn(move || store.get(&key(&format!("k/{i}"))).unwrap())
        })
        .collect();
    for w in workers {
        assert_eq!(w.join().unwrap(), "x");
    }
    let store = Arc::into_inner(store).unwrap();
    let (took, listed) = drop_and_reap(store);
    println!(
        "{} pooled connections; drop took {took:?}; its thread stayed listed {listed:?}",
        server.connections()
    );
    assert!(took < DROP_WAIT, "{took:?}");
}

/// A server that reads the request and never answers: the call ends with `Transient` once the default idle timeout
/// (30 s, SPEC §10.1.2) passes, and does not hang. 30 s of wall time, so behind `slow`.
#[cfg(feature = "slow")]
#[test]
fn a_response_that_never_comes_ends_at_the_default_idle_timeout() {
    let _serial = serial();
    let (never_tx, never_rx) = mpsc::sync_channel::<Reply>(1);
    let never_rx = Mutex::new(never_rx);
    let server = Server::start(move |_| never_rx.lock().unwrap().recv().unwrap_or(Reply::Drop));
    let store = server.store(RetryPolicy::NONE, 10);
    let (out, took) = bounded(
        "a call whose answer never comes",
        Duration::from_secs(120),
        move || {
            let start = Instant::now();
            let out = store.get(&key("never"));
            (out, start.elapsed())
        },
    );
    drop(never_tx);
    let err = out.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Transient, "{err:?}");
    assert!(
        took >= Duration::from_secs(29) && took < Duration::from_secs(60),
        "{took:?}"
    );
    println!("ended after {took:?}: {err}");
}
